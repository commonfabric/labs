/** Versioned credentials, links, and wire contracts for space invitations. */
import { hashStringOf } from "@commonfabric/data-model";
import type { PrincipalDID } from "@commonfabric/identity/did";
import {
  fromBase64url,
  toUnpaddedBase64url,
} from "@commonfabric/bytes/base64url";
import { isLoopbackHostname } from "@commonfabric/platform/loopback";
import type { Capability } from "./acl.ts";
import { SPACE_KIND_MAX_LENGTH } from "./v2/space-kind.ts";

/**
 * The admission capabilities an invitation can grant, weakest first.
 *
 * OWNER was added after version one shipped with READ and WRITE. The link
 * format and the redemption request did not change, because neither carries
 * the access: it is fixed in the issuer's signed create request and stored in
 * the service's invitation row. A service that predates OWNER refuses an
 * OWNER create with `invalid-request` and never holds an OWNER row, so no
 * version pairing turns an OWNER request into a lesser grant. Clients read
 * `SPACE_INVITE_CAPABILITY.access` from `/api/space-invites` to learn whether
 * a service issues OWNER invitations; a response without the field predates
 * them.
 */
export const INVITE_ACCESS = ["READ", "WRITE", "OWNER"] as const;

/**
 * The id of the document the invitation service moves on, on the space's
 * default branch, whenever an operation changes what `list` or `receipts`
 * return: an invitation made or withdrawn, a new receipt, or an invitation
 * retired because its issuer no longer owns the space. Its value is an
 * {@link InviteLedgerRevision}. A client that holds a session on the space's
 * default branch watches it to learn that the ledger moved, where nothing
 * else would say so: another owner's invitation, or a redemption by an identity
 * that already held the access, which writes a receipt and leaves the access
 * list as it was.
 *
 * The document says only that the ledger moved, never what it holds, so every
 * principal that may read the space may read it while the ledger stays the
 * owners'. Expiry moves nothing, since every reader compares `expiresAt` with
 * the time itself. Only the service writes it: the store refuses it in any
 * commit but a system one, the server's direct writes (`writeDocument`)
 * refuse it, and a branch restore leaves it as it is.
 *
 * A memory server whose service writes it advertises `spaceInvitesRevision`
 * in its handshake (`MemoryProtocolFlags` in `v2.ts`), so a client asks the
 * server its session is on. A session on another branch sees the document as
 * it stood when the branch was forked. A server that does not advertise it
 * writes no such document, and a client that wants to learn of a change it did
 * not make reads the ledger again itself.
 */
export const SPACE_INVITES_REVISION_DOC_ID = "of:space-invites-revision";

/**
 * The value of the document {@link SPACE_INVITES_REVISION_DOC_ID} names:
 * `revision` counts the changes to the ledger, from `1` at the first.
 */
export type InviteLedgerRevision = { revision: number };

/**
 * Host limits for version one of the invitation protocol.
 *
 * `suggestedProfile` bounds the profile an issuer may suggest for the person
 * an invitation is for (see {@link InviteProfileSuggestion}). It was added
 * after version one shipped, as OWNER was: a service whose response lacks the
 * field refuses a create carrying a suggestion with `invalid-request`, since
 * both transports refuse unknown fields, so a client reads the field before it
 * offers a suggestion.
 *
 * `preview` bounds the names an issuer may give an invitation for the person
 * opening it to read before they redeem it (see {@link InvitePreview}). It was
 * added after version one shipped, as `suggestedProfile` was: a service whose
 * response lacks the field refuses a create carrying `spaceName` or
 * `issuerName` with `invalid-request`, and has no `preview` operation, so a
 * client reads the field before it sends either. `preview.maxKindLength`
 * bounds the space kind an issuer may name the same way, and was added after
 * the names: a service whose `preview` lacks it refuses a create carrying
 * `spaceKind` with `invalid-request`, and shows no kind.
 *
 * `addressee` says the service takes an invitation addressed to one profile
 * (see {@link InviteAddressee}), redeemable by that profile's principal alone.
 * It was added after version one shipped, as the others were: a service whose
 * response lacks the field refuses a create carrying an addressee with
 * `invalid-request`, so a client reads the field before it addresses an
 * invitation, and never falls back to an unaddressed one.
 */
export const SPACE_INVITE_CAPABILITY = {
  version: 1,
  maxUses: 1000,
  maxTtlSeconds: 30 * 24 * 60 * 60,
  access: INVITE_ACCESS,
  suggestedProfile: { maxNameLength: 128, maxPictureBytes: 64 * 1024 },
  preview: { maxNameLength: 128, maxKindLength: SPACE_KIND_MAX_LENGTH },
  addressee: true,
} as const;

/**
 * The admission capability an invitation can grant. An invitation grants at
 * most its issuer's own access; since only an explicit OWNER may issue one,
 * that bound admits every value here, and redemption also requires the issuer
 * to still be an explicit OWNER.
 */
export type InviteAccess = typeof INVITE_ACCESS[number];

/** Whether a value is an access an invitation can grant. */
export function isInviteAccess(value: unknown): value is InviteAccess {
  return (INVITE_ACCESS as readonly unknown[]).includes(value);
}

/**
 * The profile an issuer suggests for the one person an invitation is for: the
 * name, and optionally the picture, the issuer knows them by. The person who
 * redeems the invitation is offered it when they make their first profile, and
 * keeps, edits, or drops it; nothing applies it on their behalf.
 *
 * `name` is a well-formed string of between 1 and
 * `SPACE_INVITE_CAPABILITY.suggestedProfile.maxNameLength` UTF-16 code units,
 * with no leading or trailing whitespace and no control character, so that
 * the service stores exactly the name it was given. `picture` is the bytes the
 * issuer offers as the person's picture, at most `maxPictureBytes` of them, in
 * unpadded base64url; the service holds them without inspecting them, as a
 * profile's own picture is held.
 */
export type InviteProfileSuggestion = {
  name: string;
  picture?: string;
};

/** Whether a value is a well-formed {@link InviteProfileSuggestion}. */
export function isInviteProfileSuggestion(
  value: unknown,
): value is InviteProfileSuggestion {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return false;
  }
  const { maxNameLength, maxPictureBytes } =
    SPACE_INVITE_CAPABILITY.suggestedProfile;
  const { name, picture, ...rest } = value as Record<string, unknown>;
  if (Object.keys(rest).length !== 0) return false;
  if (!isInviteName(name, maxNameLength)) return false;
  if (picture === undefined) return true;
  if (typeof picture !== "string" || !/^[A-Za-z0-9_-]+$/.test(picture)) {
    return false;
  }
  let bytes: Uint8Array;
  try {
    bytes = fromBase64url(picture);
  } catch {
    return false;
  }
  return bytes.length > 0 && bytes.length <= maxPictureBytes &&
    toUnpaddedBase64url(bytes) === picture;
}

/**
 * The one profile an invitation is addressed to: `profile`, the DID of the
 * profile's space, whose root is the profile, and `principal`, the principal
 * that profile represents. Only `principal` may redeem the invitation, and the
 * service checks that against the identity that signs the redemption. That
 * `profile` represents `principal` is the issuer's claim, which the service
 * checks only for its form, as it checks the names; an issuer that holds a
 * runtime reads it from the profile's label (`profileAddressee()` in
 * `@commonfabric/piece/ops`). An invitation that carries one admits one
 * identity, so its `maxUses` is 1.
 */
export type InviteAddressee = {
  principal: string;
  profile: string;
};

/** Whether a value is a well-formed {@link InviteAddressee}. */
export function isInviteAddressee(value: unknown): value is InviteAddressee {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return false;
  }
  const { principal, profile, ...rest } = value as Record<string, unknown>;
  return Object.keys(rest).length === 0 && isInvitePrincipalDID(principal) &&
    isInvitePrincipalDID(profile);
}

/**
 * Whether `value` is a name the service stores exactly as it was given: a
 * well-formed string of between 1 and `maxLength` UTF-16 code units, with no
 * leading or trailing whitespace and no control character.
 */
export function isInviteName(
  value: unknown,
  maxLength: number,
): value is string {
  return typeof value === "string" && value.length > 0 &&
    value.length <= maxLength && value.isWellFormed() &&
    value.trim() === value && !/\p{Cc}/u.test(value);
}

/**
 * Whether `value` is a well-formed `spaceName` or `issuerName`: a name of at
 * most `SPACE_INVITE_CAPABILITY.preview.maxNameLength` UTF-16 code units, as
 * {@link isInviteName} judges it.
 */
export function isInvitePreviewName(value: unknown): value is string {
  return isInviteName(value, SPACE_INVITE_CAPABILITY.preview.maxNameLength);
}

/**
 * Issuance parameters, signed by a current explicit space owner. An
 * invitation that carries a `suggestedProfile` or an `addressee` is for one
 * person, so its `maxUses` is 1. `spaceName` and `issuerName` are the names the issuer gives
 * the space and themself, and `spaceKind` the kind it says the space is, a
 * well-formed kind as `isSpaceKind()` judges one, for the person opening the
 * invitation to read before they redeem it (see {@link InvitePreview}); any
 * invitation may carry them.
 */
export type CreateInvite = {
  inviteId: string;
  codeVerifier: string;
  ttlSeconds: number;
  access: InviteAccess;
  maxUses?: number;
  suggestedProfile?: InviteProfileSuggestion;
  spaceName?: string;
  issuerName?: string;
  spaceKind?: string;
  addressee?: InviteAddressee;
};

/**
 * What the person holding an invitation's code may read before redeeming it:
 * the access it grants, the names its issuer gave the space and themself, the
 * kind its issuer says the space is, and the profile its issuer suggests for
 * them, each while the service holds it. The names and the kind are the
 * issuer's claims, as the suggestion is; the service checks only their form.
 * A preview of an invitation made with no kind names none, and a reader that
 * does not know the field passes over it. An invitation addressed to a profile
 * is previewed by its addressee alone, whose preview names the `addressee`. A
 * preview consumes no use and grants nothing.
 */
export type InvitePreview = {
  access: InviteAccess;
  spaceName?: string;
  issuerName?: string;
  spaceKind?: string;
  suggestedProfile?: InviteProfileSuggestion;
  addressee?: InviteAddressee;
};

/**
 * Public, owner-visible metadata while an invitation remains active, with the
 * profile it is addressed to, when it is addressed to one.
 */
export type InviteMetadata = {
  inviteId: string;
  issuedBy: string;
  createdAt: number;
  expiresAt: number;
  access: InviteAccess;
  maxUses: number;
  usedCount: number;
  remainingUses: number;
  addressee?: InviteAddressee;
};

/** The only durable redemption history. */
export type InviteRedemption = {
  inviteId: string;
  did: string;
};

/**
 * A successful admission decision and current ACL observation, with the
 * profile the issuer suggested for the redeemer and the profile the invitation
 * is addressed to, each when the invitation carries one and the service still
 * holds it.
 */
export type RedeemReceipt = {
  outcome: "redeemed" | "already-redeemed";
  redemption: InviteRedemption;
  currentAccess: Capability | null;
  suggestedProfile?: InviteProfileSuggestion;
  addressee?: InviteAddressee;
};

/**
 * The non-secret destination and fragment secret in an invitation link.
 *
 * `inviter` is a display hint naming who issued the invitation. Anyone who
 * holds the link can change it, it is not bound into the code verifier, and it
 * is checked only syntactically here. A recipient cannot read the space ACL
 * before redeeming, and after redeeming an ACL check can show at most that the
 * DID is an owner (the issuer must still own the space at first redemption),
 * not that it issued this link (the issuer, `issuedBy`, is visible only to
 * owners). Treat it as a hint bounded by that access check.
 */
export interface InviteLink {
  host: string;
  space: string;
  inviteId: string;
  code: string;
  inviter?: string;
}

/** Structured protocol refusals, without private invite metadata. */
export class SpaceInviteError extends Error {
  #code: string;

  /** Creates a refusal identified by a stable machine-readable code. */
  constructor(code: string) {
    super(code);
    this.#code = code;
  }

  /** Stable refusal code. */
  get code(): string {
    return this.#code;
  }
}

/**
 * Canonical secure service origin, allowing loopback HTTP for development, or
 * `undefined` for a host that is not one.
 */
export function inviteHostOrigin(host: string): string | undefined {
  if (!URL.canParse(host)) return undefined;
  const url = new URL(host);
  const loopback = isLoopbackHostname(url.hostname);
  if (
    url.username || url.password || url.pathname !== "/" || url.search ||
    url.hash ||
    !(url.protocol === "https:" || (url.protocol === "http:" && loopback))
  ) {
    return undefined;
  }
  return url.origin;
}

/** Canonical secure service origin, allowing loopback HTTP for development. */
export function normalizeInviteHost(host: string): string {
  const origin = inviteHostOrigin(host);
  if (origin === undefined) throw new SpaceInviteError("invalid-host");
  return origin;
}

/** Whether a value is the canonical unpadded encoding of exactly 32 bytes. */
export function isInviteSecret(value: unknown): value is string {
  if (typeof value !== "string" || !/^[A-Za-z0-9_-]{43}$/.test(value)) {
    return false;
  }
  let bytes: Uint8Array;
  try {
    bytes = fromBase64url(value);
  } catch {
    // Text with nonzero bits past its last whole byte, which no encoder writes.
    return false;
  }
  return bytes.length === 32 && toUnpaddedBase64url(bytes) === value;
}

/** Whether an invite ID is bounded, opaque, and safe as a protocol identifier. */
export function isInviteId(value: unknown): value is string {
  return typeof value === "string" && /^[A-Za-z0-9_-]{22,64}$/.test(value);
}

/**
 * Whether a space or inviter has a principal's DID spelling accepted by invite
 * routes: a base58btc `did:key`, or an ML-DSA-65 key's `did:peer:3`. The check
 * is syntactic only.
 */
export function isInvitePrincipalDID(value: unknown): value is PrincipalDID {
  return typeof value === "string" &&
    /^did:(?:key:z[1-9A-HJ-NP-Za-km-z]{20,120}|peer:3zQm[1-9A-HJ-NP-Za-km-z]{44})$/
      .test(value);
}

/**
 * Generates independent opaque credentials using the platform RNG. The invite
 * ID begins with a letter, so a command line never reads it as an option.
 */
export function createInviteCredentials(): { inviteId: string; code: string } {
  const id = crypto.getRandomValues(new Uint8Array(16));
  // A first byte below 0x80 encodes as a first character in A-Z or a-f.
  id[0] &= 0x7f;
  return {
    inviteId: toUnpaddedBase64url(id),
    code: toUnpaddedBase64url(crypto.getRandomValues(new Uint8Array(32))),
  };
}

/** Hashes a code with a versioned host, space, and invite-ID binding. */
export function inviteCodeVerifier(link: InviteLink): string {
  const host = normalizeInviteHost(link.host);
  if (
    !isInvitePrincipalDID(link.space) || !isInviteId(link.inviteId) ||
    !isInviteSecret(link.code)
  ) {
    throw new SpaceInviteError("invalid-request");
  }
  return hashStringOf([
    "commonfabric-space-invite-v1",
    host,
    link.space,
    link.inviteId,
    link.code,
  ]);
}

/**
 * The custom URL scheme of the invitation link format, shared by every Weaver
 * from any maker as `mailto:` is shared by mail clients, so a browser can hand
 * an invitation to whichever Weaver its owner chose without anyone keeping a
 * list of Weavers. The scheme has three actions, each named by the URL's host:
 *
 * - `fbrc://join?host&space&invite[&inviter]#code=…` is an invitation, with
 *   the query and fragment of the canonical `https` link (see
 *   {@link buildInviteLink}). On Android the code arrives instead as the
 *   intent's `S.code` extra, and the URL has no fragment; pass it to
 *   {@link parseInviteLink} as `options.code`.
 * - `fbrc://setup?n=<nonce>` is a Weaver's setup reply: the page a Weaver opens
 *   while making itself the browser's default for the scheme answers on it,
 *   and the Weaver accepts only a nonce it issued. It is never an invitation,
 *   and {@link parseInviteLink} returns undefined for it.
 *
 * - `fbrc://space?host&space` is a link to a space, which grants nothing
 *   (`parseSpaceLink` in `./space-links.ts`).
 *
 * Each action's parser returns undefined for every other action, including
 * ones added later, so that a newer link reaches an older reader as one it
 * does not know rather than as a malformed one. Each refuses a malformed URL
 * of its own action, and {@link parseInviteLink} also refuses a scheme URL
 * that names no action (`fbrc:join?…`).
 */
export const INVITE_LINK_SCHEME = "fbrc";

/**
 * Whether `url`, a URL on {@link INVITE_LINK_SCHEME}, names `action`: false
 * for another action, so that each action's parser passes over the others,
 * including ones added later. Throws `invalid-link` for a URL that names no
 * action (`fbrc:join?…`, `fbrc:///join?…`) or names `action` malformed (in
 * another case, with a port, credentials or a path), as every parser of the
 * scheme must.
 */
export function isSchemeAction(url: URL, action: string): boolean {
  if (url.host === "") throw new SpaceInviteError("invalid-link");
  if (url.hostname.toLowerCase() !== action) return false;
  if (
    url.host !== action || url.pathname !== "" || url.username || url.password
  ) throw new SpaceInviteError("invalid-link");
  return true;
}

/**
 * The query keys that make a `/join` or `/open` URL an invitation, so that one
 * carrying none of them, such as another site's `/open?id=…`, is not one.
 */
const INVITE_LINK_QUERY_KEYS = ["host", "space", "invite"] as const;

/**
 * Builds the canonical join link, `/join?host&space&invite[&inviter]#code`, on
 * the `shell` origin, with the secret carried only in its fragment. The
 * optional `inviter` is an unverified claim; see {@link InviteLink}.
 * {@link parseInviteLink} documents the other forms of the same invitation.
 */
export function buildInviteLink(shell: string, invite: InviteLink): URL {
  inviteCodeVerifier(invite);
  if (invite.inviter !== undefined && !isInvitePrincipalDID(invite.inviter)) {
    throw new SpaceInviteError("invalid-request");
  }
  const url = new URL("/join", normalizeInviteHost(shell));
  url.search = new URLSearchParams({
    host: normalizeInviteHost(invite.host),
    space: invite.space,
    invite: invite.inviteId,
    ...(invite.inviter === undefined ? {} : { inviter: invite.inviter }),
  }).toString();
  url.hash = new URLSearchParams({ code: invite.code }).toString();
  return url;
}

/**
 * Parses an invitation link in any of its forms, each carrying the same query
 * (`host`, `space`, `invite`, and optionally `inviter`) and nothing else:
 *
 * - `https://<origin>/join?…#code=…`, the canonical link
 *   {@link buildInviteLink} makes, on any secure origin or loopback HTTP;
 * - `https://<origin>/open?…#code=…`, the same link from a person who asked to
 *   open it in Weaver rather than on the web;
 * - `fbrc://join?…#code=…`, the {@link INVITE_LINK_SCHEME} form, in which
 *   `join` is the URL's host and its path is empty;
 * - `fbrc://join?…` with no fragment, given `options.code`, as Android
 *   delivers the scheme form: the code travels as the intent's `S.code` extra,
 *   because Android's `intent:` URL keeps its own fields in the fragment.
 *
 * Every form yields the same result, so the result does not say which form it
 * came from, and it reports no origin of the link itself: `host` is always the
 * service named in the query, which the code verifier binds, never the link's
 * origin or the scheme form's `join`.
 *
 * A URL that is not an invitation returns undefined: another scheme's URL on
 * any path but `/join` or `/open`, a `/join` or `/open` URL whose query names
 * none of `host`, `space`, and `invite`, and any {@link INVITE_LINK_SCHEME}
 * action but `join`, such as the setup reply, `fbrc://setup?…`, or a space
 * link, `fbrc://space?…`. Anything else throws a secret-free
 * {@link SpaceInviteError}: `invalid-link` for a malformed invitation,
 * including a malformed `join` URL such as `fbrc://JOIN?…` or
 * `fbrc://join/?…`, or a scheme URL naming no action, such as `fbrc:join?…`;
 * `invalid-link` too for a code given both in a fragment and in
 * `options.code`, or in `options.code` beside a `/join` or `/open` invitation.
 * A URL that is not an invitation returns undefined whatever `options.code`
 * holds. A returned `inviter` is the link's unverified claim; see
 * {@link InviteLink}.
 */
export function parseInviteLink(
  link: string | URL,
  options: { code?: string } = {},
): (InviteLink & { space: PrincipalDID; inviter?: PrincipalDID }) | undefined {
  let url: URL;
  try {
    url = new URL(link);
  } catch {
    throw new SpaceInviteError("invalid-link");
  }
  if (url.protocol === `${INVITE_LINK_SCHEME}:`) {
    // Another action, such as the setup reply or a space link, or one added
    // later, is not an invitation: an older reader then sees a link it does
    // not know rather than a malformed one.
    if (!isSchemeAction(url, "join")) return undefined;
  } else {
    if (
      (url.pathname !== "/join" && url.pathname !== "/open") ||
      !INVITE_LINK_QUERY_KEYS.some((key) => url.searchParams.has(key))
    ) return undefined;
    normalizeInviteHost(url.origin);
    if (options.code !== undefined) throw new SpaceInviteError("invalid-link");
  }
  const fragment = new URLSearchParams(url.hash.slice(1));
  if (
    url.username || url.password ||
    !["host,invite,space", "host,invite,inviter,space"].includes(
      [...url.searchParams.keys()].sort().join(","),
    ) ||
    (options.code === undefined
      ? [...fragment.keys()].join(",") !== "code"
      : url.hash !== "")
  ) throw new SpaceInviteError("invalid-link");
  const space = url.searchParams.get("space");
  if (!isInvitePrincipalDID(space)) throw new SpaceInviteError("invalid-link");
  const inviter = url.searchParams.get("inviter");
  if (inviter !== null && !isInvitePrincipalDID(inviter)) {
    throw new SpaceInviteError("invalid-link");
  }
  const invite = {
    host: normalizeInviteHost(url.searchParams.get("host")!),
    space,
    inviteId: url.searchParams.get("invite")!,
    code: options.code ?? fragment.get("code")!,
    ...(inviter === null ? {} : { inviter }),
  };
  inviteCodeVerifier(invite);
  return invite;
}
