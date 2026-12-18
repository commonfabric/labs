/** Private invitation records share the space engine's ACL transaction. */
import { hasPrincipalMethod } from "@commonfabric/identity/did";
import { isPlainObject } from "@commonfabric/js-values/types";
import {
  type ACL,
  aclDocId,
  hasConcreteOwner,
  isACL,
  isCapable,
  isDeletionTombstone,
} from "../acl.ts";
import {
  type CreateInvite,
  type InviteAccess,
  type InviteAddressee,
  inviteCodeVerifier,
  type InviteLedgerRevision,
  type InviteMetadata,
  type InvitePreview,
  type InviteProfileSuggestion,
  type InviteRedemption,
  isInviteAccess,
  isInviteAddressee,
  isInviteId,
  isInvitePreviewName,
  isInviteProfileSuggestion,
  isInviteSecret,
  type RedeemReceipt,
  SPACE_INVITE_CAPABILITY,
  SPACE_INVITES_REVISION_DOC_ID,
  SpaceInviteError,
} from "../space-invites.ts";
import { isSpaceKind } from "./space-kind.ts";
import {
  type AppliedCommit,
  type ApplyCommitOptions,
  type Engine,
  read,
  runAtomicCommit,
  serverSeq,
} from "./engine.ts";

/** Typed operations admitted only through the authenticated service boundary. */
export type InviteOperation =
  | { operation: "create"; body: CreateInvite }
  | { operation: "redeem"; body: { inviteId: string; code: string } }
  | { operation: "preview"; body: { inviteId: string; code: string } }
  | { operation: "revoke"; body: { inviteId: string } }
  | { operation: "list"; body: Record<string, never> }
  | { operation: "receipts"; body: { inviteId?: string } };

/**
 * Returns the invitation operation a wire message names, or `null` when
 * `operation` names none or `body` is not that operation's shape: a record
 * holding exactly the operation's fields, each of its type. The values
 * themselves — an identifier's form, a lifetime's range — are
 * `executeInvite()`'s to judge.
 */
export function parseInviteOperation(
  operation: unknown,
  body: unknown,
): InviteOperation | null {
  if (!isPlainObject(body)) return null;
  const keys = Object.keys(body);
  const only = (...allowed: string[]) =>
    keys.every((key) => allowed.includes(key));
  switch (operation) {
    case "create": {
      const {
        inviteId,
        codeVerifier,
        access,
        ttlSeconds,
        maxUses,
        suggestedProfile,
        spaceName,
        issuerName,
        spaceKind,
        addressee,
      } = body;
      if (
        !only(
          "inviteId",
          "codeVerifier",
          "access",
          "ttlSeconds",
          "maxUses",
          "suggestedProfile",
          "spaceName",
          "issuerName",
          "spaceKind",
          "addressee",
        ) ||
        typeof inviteId !== "string" || typeof codeVerifier !== "string" ||
        !isInviteAccess(access) || typeof ttlSeconds !== "number" ||
        (maxUses !== undefined && typeof maxUses !== "number") ||
        (suggestedProfile !== undefined &&
          !isSuggestionShape(suggestedProfile)) ||
        (spaceName !== undefined && typeof spaceName !== "string") ||
        (issuerName !== undefined && typeof issuerName !== "string") ||
        (spaceKind !== undefined && typeof spaceKind !== "string") ||
        (addressee !== undefined && !isAddresseeShape(addressee))
      ) return null;
      return {
        operation,
        body: {
          inviteId,
          codeVerifier,
          access,
          ttlSeconds,
          ...(maxUses === undefined ? {} : { maxUses }),
          ...(suggestedProfile === undefined ? {} : { suggestedProfile }),
          ...(spaceName === undefined ? {} : { spaceName }),
          ...(issuerName === undefined ? {} : { issuerName }),
          ...(spaceKind === undefined ? {} : { spaceKind }),
          ...(addressee === undefined ? {} : { addressee }),
        },
      };
    }
    case "redeem":
    case "preview": {
      const { inviteId, code } = body;
      if (
        !only("inviteId", "code") || typeof inviteId !== "string" ||
        typeof code !== "string"
      ) return null;
      return { operation, body: { inviteId, code } };
    }
    case "revoke": {
      const { inviteId } = body;
      if (!only("inviteId") || typeof inviteId !== "string") return null;
      return { operation, body: { inviteId } };
    }
    case "list":
      return keys.length === 0 ? { operation, body: {} } : null;
    case "receipts": {
      const { inviteId } = body;
      if (
        !only("inviteId") ||
        (inviteId !== undefined && typeof inviteId !== "string")
      ) return null;
      return { operation, body: inviteId === undefined ? {} : { inviteId } };
    }
    default:
      return null;
  }
}

/**
 * Whether `value` has the fields of an `InviteProfileSuggestion`, each of its
 * type; its values are `executeInvite()`'s to judge.
 */
function isSuggestionShape(value: unknown): value is InviteProfileSuggestion {
  if (!isPlainObject(value)) return false;
  const { name, picture, ...rest } = value;
  return Object.keys(rest).length === 0 && typeof name === "string" &&
    (picture === undefined || typeof picture === "string");
}

/**
 * Whether `value` has the fields of an `InviteAddressee`, each of its type;
 * its values are `executeInvite()`'s to judge.
 */
function isAddresseeShape(value: unknown): value is InviteAddressee {
  if (!isPlainObject(value)) return false;
  const { principal, profile, ...rest } = value;
  return Object.keys(rest).length === 0 && typeof principal === "string" &&
    typeof profile === "string";
}

/** Common envelope, supplied by the server rather than by the request body. */
export type InviteRequest = InviteOperation & {
  host: string;
  space: string;
  principal: string;
  now: number | (() => number);
  /** Whether the principal is a configured service DID, which holds OWNER on
   *  every space. Effective access only; invitation administration requires
   *  explicit OWNER. */
  implicitOwner?: boolean;
};

/** Result and optional durable commits for server publication. */
export interface InviteResult {
  /** What the operation returns to its caller. */
  result:
    | InviteMetadata
    | InviteMetadata[]
    | InviteRedemption[]
    | RedeemReceipt
    | InvitePreview
    | { revoked: true };

  /** A redemption's grant: the ACL-only commit raising the redeemer's access. */
  commit?: AppliedCommit;

  /**
   * The commit that moved the ledger's revision document on
   * ({@link SPACE_INVITES_REVISION_DOC_ID}), present when the operation changed
   * what `list` or `receipts` return.
   */
  revision?: AppliedCommit;
}

/**
 * What {@link applyInvite} did: the operation's result, or the code the service
 * refused it with, beside every commit it made. A refusal can have committed
 * too, since cleanup is committed whatever the outcome, and so is a
 * redemption's retirement of an invitation whose issuer no longer owns the
 * space.
 */
export type InviteOutcome =
  | InviteResult
  | { failure: string; commit?: never; revision?: AppliedCommit };

/** The `apply` a {@link runAtomicCommit} callback is given. */
type Apply = (options: ApplyCommitOptions) => AppliedCommit;

interface ActiveRow {
  inviteId: string;
  codeVerifier: string;
  issuedBy: string;
  createdAt: number;
  expiresAt: number;
  access: InviteAccess;
  maxUses: number;
  ttlSeconds: number;

  /** The principal of the profile the invitation is addressed to, if any. */
  addresseePrincipal: string | null;

  /** The space of the profile the invitation is addressed to, if any. */
  addresseeProfile: string | null;
}

// CF1 permits at most 300 seconds of lifetime and 60 seconds of future skew.
// One extra second covers its integer-second freshness comparison boundary.
const CREATE_REPLAY_WINDOW_MS = 361_000;
// REAL retains safe-integer epoch milliseconds with the driver's default
// numeric decoding, whose INTEGER reads are otherwise limited to 32 bits.
const TABLES = `
CREATE TABLE IF NOT EXISTS space_invites (
  inviteId TEXT PRIMARY KEY, codeVerifier TEXT NOT NULL, issuedBy TEXT NOT NULL,
  createdAt REAL NOT NULL, expiresAt REAL NOT NULL, access TEXT NOT NULL,
  maxUses INTEGER NOT NULL, ttlSeconds INTEGER NOT NULL,
  addresseePrincipal TEXT, addresseeProfile TEXT
);
CREATE TABLE IF NOT EXISTS space_invite_redemptions (
  inviteId TEXT NOT NULL, did TEXT NOT NULL, PRIMARY KEY(inviteId,did)
);
CREATE TABLE IF NOT EXISTS space_invite_rejections (
  inviteId TEXT PRIMARY KEY, rejectUntil REAL NOT NULL
);
CREATE TABLE IF NOT EXISTS space_invite_suggestions (
  inviteId TEXT PRIMARY KEY, issuedBy TEXT NOT NULL, name TEXT NOT NULL,
  picture TEXT, expiresAt REAL NOT NULL
);
CREATE TABLE IF NOT EXISTS space_invite_previews (
  inviteId TEXT PRIMARY KEY, issuedBy TEXT NOT NULL, access TEXT NOT NULL,
  spaceName TEXT, issuerName TEXT, expiresAt REAL NOT NULL, spaceKind TEXT,
  addresseePrincipal TEXT, addresseeProfile TEXT
);`;

/** Returns how many principals have redeemed the invitation `inviteId`. */
function usedCountOf(db: Engine["database"], inviteId: string): number {
  return db.prepare(
    "SELECT count(*) AS count FROM space_invite_redemptions WHERE inviteId = ?",
  ).get<{ count: number }>(inviteId)!.count;
}

/**
 * Deletes the active invitation `inviteId`, and returns whether there was one
 * to delete. One nobody has redeemed is recorded as rejected until `now` plus
 * the creation replay window, so a `create` sent again in that time does not
 * make it anew.
 */
function removeInvite(
  db: Engine["database"],
  inviteId: string,
  now: number,
): boolean {
  const deleted = db.prepare("DELETE FROM space_invites WHERE inviteId = ?")
    .run(inviteId) > 0;
  if (usedCountOf(db, inviteId) === 0) {
    db.prepare(
      "INSERT INTO space_invite_rejections VALUES (?, ?) ON CONFLICT(inviteId) DO UPDATE SET rejectUntil = max(rejectUntil, excluded.rejectUntil)",
    ).run(inviteId, now + CREATE_REPLAY_WINDOW_MS);
  }
  return deleted;
}

/**
 * Deletes what the invitation `inviteId` shows a holder: its suggested
 * profile and its preview.
 */
function forgetShown(db: Engine["database"], inviteId: string): void {
  db.prepare("DELETE FROM space_invite_suggestions WHERE inviteId = ?")
    .run(inviteId);
  db.prepare("DELETE FROM space_invite_previews WHERE inviteId = ?")
    .run(inviteId);
}

/**
 * The columns a store made before them lacks, by table, in the order the
 * additions put them: `spaceKind`, added when previews came to name a kind,
 * and the addressee's, added when invitations came to be addressed. In such a
 * store every row reads as naming no kind and addressed to no one. A table
 * {@link TABLES} makes has them already, last, as the additions put them.
 */
const ADDED_COLUMNS: ReadonlyArray<readonly [string, readonly string[]]> = [
  ["space_invites", ["addresseePrincipal", "addresseeProfile"]],
  [
    "space_invite_previews",
    ["spaceKind", "addresseePrincipal", "addresseeProfile"],
  ],
];

/**
 * Adds each of {@link ADDED_COLUMNS} that its table lacks, as a `TEXT` column
 * holding `NULL` in every row already there.
 */
function addMissingColumns(db: Engine["database"]): void {
  for (const [table, added] of ADDED_COLUMNS) {
    const held = new Set(
      db.prepare(`PRAGMA table_info(${table})`).all<{ name: string }>()
        .map((column) => column.name),
    );
    for (const column of added) {
      if (!held.has(column)) {
        db.exec(`ALTER TABLE ${table} ADD COLUMN ${column} TEXT`);
      }
    }
  }
}

/**
 * The addressee two columns of a row hold, or `undefined` for a row addressed
 * to no one.
 */
function addresseeOf(
  row: { addresseePrincipal: string | null; addresseeProfile: string | null },
): InviteAddressee | undefined {
  return row.addresseePrincipal === null || row.addresseeProfile === null
    ? undefined
    : { principal: row.addresseePrincipal, profile: row.addresseeProfile };
}

/**
 * Applies admission, receipts, and any ACL grant in one durable transaction,
 * and in that same transaction moves the ledger's revision document on when the
 * operation changed what `list` or `receipts` return. Returns a refusal as a
 * value beside what it committed, so that a caller can publish the commits
 * before it reports the refusal; {@link executeInvite} throws it instead.
 *
 * @throws SpaceInviteError for an operation it cannot attempt at all: an
 *   invalid envelope (`invalid-request`), or a deleted space (`space-deleted`).
 */
export function applyInvite(
  engine: Engine,
  request: InviteRequest,
): InviteOutcome {
  // Whether the operation changed what `list` or `receipts` return.
  let moved = false;
  const decide = (apply: Apply) => {
    const db = engine.database;
    db.exec(TABLES);
    addMissingColumns(db);
    const { space, principal } = request;
    const now = typeof request.now === "function" ? request.now() : request.now;
    if (
      !Number.isSafeInteger(now) || now < 0 || !hasPrincipalMethod(principal) ||
      !hasPrincipalMethod(space)
    ) {
      throw new SpaceInviteError("invalid-request");
    }
    // No invitation operation acts on a deleted space, inside the transaction
    // it would run in, so a deletion another connection committed is seen
    // here too (INV-15).
    if (isDeletionTombstone(read(engine, { id: aclDocId(space) })?.value)) {
      throw new SpaceInviteError("space-deleted");
    }
    const remove = (inviteId: string) => removeInvite(db, inviteId, now);
    const usedCount = (inviteId: string) => usedCountOf(db, inviteId);
    // An invitation's suggested profile, and what its preview shows, outlive
    // the row's exhaustion, so a redeemer whose receipt was lost reads them
    // again on retry. They are forgotten when the invitation expires or is
    // revoked, and when the issuer they keep for this no longer owns the
    // space.
    const forgetSuggestion = (inviteId: string) => forgetShown(db, inviteId);
    const previewNames = (inviteId: string) => {
      const row = db.prepare(
        "SELECT issuedBy, access, spaceName, issuerName, spaceKind, addresseePrincipal, addresseeProfile FROM space_invite_previews WHERE inviteId = ?",
      ).get<{
        issuedBy: string;
        access: InviteAccess;
        spaceName: string | null;
        issuerName: string | null;
        spaceKind: string | null;
        addresseePrincipal: string | null;
        addresseeProfile: string | null;
      }>(inviteId);
      if (row === undefined) return undefined;
      const addressee = addresseeOf(row);
      return {
        issuedBy: row.issuedBy,
        access: row.access,
        ...(row.spaceName === null ? {} : { spaceName: row.spaceName }),
        ...(row.issuerName === null ? {} : { issuerName: row.issuerName }),
        ...(row.spaceKind === null ? {} : { spaceKind: row.spaceKind }),
        ...(addressee === undefined ? {} : { addressee }),
      };
    };
    const suggestion = (inviteId: string) => {
      const row = db.prepare(
        "SELECT issuedBy, name, picture FROM space_invite_suggestions WHERE inviteId = ?",
      ).get<{ issuedBy: string; name: string; picture: string | null }>(
        inviteId,
      );
      return row === undefined ? undefined : {
        issuedBy: row.issuedBy,
        profile: {
          name: row.name,
          ...(row.picture === null ? {} : { picture: row.picture }),
        } satisfies InviteProfileSuggestion,
      };
    };
    // A receipt names the suggestion and the addressee the service keeps
    // beside the invitation, while its issuer still owns the space.
    const withKept = (
      receipt: RedeemReceipt,
      acl: ACL | null,
    ): RedeemReceipt => {
      const { inviteId } = receipt.redemption;
      const held = suggestion(inviteId);
      const names = previewNames(inviteId);
      const addressee = names?.addressee;
      if (held === undefined && addressee === undefined) return receipt;
      const issuedBy = held?.issuedBy ?? names?.issuedBy;
      if (acl?.[issuedBy as keyof ACL] !== "OWNER") {
        forgetSuggestion(inviteId);
        return receipt;
      }
      return {
        ...receipt,
        ...(held === undefined ? {} : { suggestedProfile: held.profile }),
        ...(addressee === undefined ? {} : { addressee }),
      };
    };
    const metadata = (row: ActiveRow): InviteMetadata => {
      const count = usedCount(row.inviteId);
      const addressee = addresseeOf(row);
      return {
        inviteId: row.inviteId,
        issuedBy: row.issuedBy,
        createdAt: row.createdAt,
        expiresAt: row.expiresAt,
        access: row.access,
        maxUses: row.maxUses,
        usedCount: count,
        remainingUses: row.maxUses - count,
        ...(addressee === undefined ? {} : { addressee }),
      };
    };
    // An invitation addressed to a profile admits that profile's principal
    // alone. The addressee is read from the row that admits, never from what
    // is kept beside it, so no admission outlives the check.
    const addressedElsewhere = (row: ActiveRow) =>
      row.addresseePrincipal !== null && row.addresseePrincipal !== principal;
    // Cleanup is committed even when admission is refused. Refusals therefore
    // leave the callback as values and are thrown after the transaction ends.
    db.prepare("DELETE FROM space_invite_rejections WHERE rejectUntil < ?").run(
      now,
    );
    db.prepare("DELETE FROM space_invite_suggestions WHERE expiresAt <= ?").run(
      now,
    );
    db.prepare("DELETE FROM space_invite_previews WHERE expiresAt <= ?").run(
      now,
    );
    // Deleting an expired row moves no revision: every reader already
    // treats the invitation as gone from `expiresAt` on.
    for (
      const row of db.prepare(
        "SELECT inviteId FROM space_invites WHERE expiresAt <= ?",
      ).all<{ inviteId: string }>(now)
    ) remove(row.inviteId);
    const value = read(engine, { id: aclDocId(space) })?.value;
    const acl: ACL | null = isACL(value) && hasConcreteOwner(value)
      ? value
      : null;
    const capability = () =>
      request.implicitOwner
        ? "OWNER" as const
        : acl === null
        ? null
        : acl[principal as keyof ACL] ?? acl["*"] ?? null;
    const failure = (code: string) => ({ failure: code } as const);
    if (request.operation === "preview") {
      // A preview reads; it consumes no use, grants nothing, and records no
      // receipt. Every reason it is refused gives the one refusal, so the
      // code is what learns whether an invitation exists. As on redemption,
      // an identity holding a receipt for the invitation needs no active
      // row, and its preview comes from what the service keeps beside it.
      const { inviteId, code } = request.body;
      if (!isInviteId(inviteId) || !isInviteSecret(code)) {
        return failure("invalid-request");
      }
      const redeemed = db.prepare(
        "SELECT did FROM space_invite_redemptions WHERE inviteId = ? AND did = ?",
      ).get(inviteId, principal) !== undefined;
      const row = db.prepare("SELECT * FROM space_invites WHERE inviteId = ?")
        .get<ActiveRow>(inviteId);
      if (
        !redeemed && (
          row === undefined ||
          row.codeVerifier !==
            inviteCodeVerifier({ host: request.host, space, inviteId, code }) ||
          usedCount(inviteId) >= row.maxUses
        )
      ) return failure("invite-unavailable");
      const names = previewNames(inviteId);
      const issuedBy = row?.issuedBy ?? names?.issuedBy;
      const access = row?.access ?? names?.access;
      if (issuedBy === undefined || access === undefined) {
        return failure("invite-unavailable");
      }
      // An issuer who no longer owns the space cannot honor the invitation.
      // Retiring it is `retireUnownedInvites()`'s, and a redemption's: a
      // preview changes nothing that `list` or `receipts` return.
      if (acl?.[issuedBy as keyof ACL] !== "OWNER") {
        return failure("invite-unavailable");
      }
      // Only the addressee reads what an addressed invitation shows. Anyone
      // else holding the code learns only that it is not for them. An
      // identity holding a receipt is the addressee, the one identity it
      // admits.
      if (!redeemed && (row === undefined || addressedElsewhere(row))) {
        return failure("not-addressee");
      }
      const held = suggestion(inviteId)?.profile;
      const result: InvitePreview = {
        access,
        ...(names?.spaceName === undefined
          ? {}
          : { spaceName: names.spaceName }),
        ...(names?.issuerName === undefined
          ? {}
          : { issuerName: names.issuerName }),
        ...(names?.spaceKind === undefined
          ? {}
          : { spaceKind: names.spaceKind }),
        ...(held === undefined ? {} : { suggestedProfile: held }),
        ...(names?.addressee === undefined
          ? {}
          : { addressee: names.addressee }),
      };
      return { result };
    }
    if (request.operation === "redeem") {
      const { inviteId, code } = request.body;
      if (!isInviteId(inviteId) || !isInviteSecret(code)) {
        return failure("invalid-request");
      }
      const redemption = { inviteId, did: principal };
      const receipt = db.prepare(
        "SELECT did FROM space_invite_redemptions WHERE inviteId = ? AND did = ?",
      ).get(inviteId, principal);
      if (receipt) {
        return {
          result: withKept({
            outcome: "already-redeemed",
            redemption,
            currentAccess: capability(),
          }, acl),
        };
      }
      const row = db.prepare("SELECT * FROM space_invites WHERE inviteId = ?")
        .get<ActiveRow>(inviteId);
      if (!row) return failure("invite-unavailable");
      // An invitation `retireUnownedInvites()` did not reach is retired by
      // the redemption that finds its issuer no longer owns the space.
      if (!acl || acl[row.issuedBy as keyof ACL] !== "OWNER") {
        if (remove(inviteId)) moved = true;
        forgetSuggestion(inviteId);
        return failure("invite-unavailable");
      }
      if (
        row.codeVerifier !==
          inviteCodeVerifier({ host: request.host, space, inviteId, code }) ||
        usedCount(inviteId) >= row.maxUses
      ) return failure("invite-unavailable");
      if (addressedElsewhere(row)) return failure("not-addressee");
      const current = capability();
      // An entry of the principal's own is what makes it a member, and the
      // grant to every principal admits it without one, so a redemption
      // writes the invitation's entry where that grant is at the
      // invitation's level too. Where the grant is stronger it writes none:
      // an entry of the principal's own overrides the grant, so one at the
      // invitation's level would take the stronger access away, and one at
      // the grant's would outlast the grant with more than the invitation
      // gives.
      const joins = !request.implicitOwner && current === row.access &&
        acl[principal as keyof ACL] === undefined;
      let commit: AppliedCommit | undefined;
      if (current === null || !isCapable(current, row.access) || joins) {
        const updated = { ...acl, [principal]: row.access };
        commit = apply({
          sessionId: "invite-service",
          space,
          principal,
          commitClass: "system",
          commit: {
            localSeq: serverSeq(engine) + 1,
            reads: { confirmed: [], pending: [] },
            operations: [{
              op: "set",
              id: aclDocId(space),
              value: { value: updated },
            }],
          },
        });
      }
      db.prepare("INSERT INTO space_invite_redemptions VALUES (?, ?)").run(
        inviteId,
        principal,
      );
      moved = true;
      if (usedCount(inviteId) === row.maxUses) remove(inviteId);
      return {
        result: withKept({
          outcome: "redeemed",
          redemption,
          currentAccess: current !== null && isCapable(current, row.access)
            ? current
            : row.access,
        }, acl),
        ...(commit ? { commit } : {}),
      };
    }
    const administrator = acl?.[principal as keyof ACL];
    if (administrator !== "OWNER") return failure("not-owner");
    switch (request.operation) {
      case "create": {
        const body = request.body;
        const maxUses = body.maxUses ?? 1;
        if (
          !isInviteId(body.inviteId) || !isInviteSecret(body.codeVerifier) ||
          // An invitation grants at most its issuer's own access. Only an
          // explicit OWNER reaches this point, so today every InviteAccess
          // passes; the bound stays here so that admitting lesser issuers
          // later cannot let a WRITE holder mint an OWNER link.
          !isInviteAccess(body.access) ||
          !isCapable(administrator, body.access) ||
          !Number.isSafeInteger(maxUses) || maxUses < 1 ||
          maxUses > SPACE_INVITE_CAPABILITY.maxUses ||
          !Number.isSafeInteger(body.ttlSeconds) || body.ttlSeconds < 1 ||
          body.ttlSeconds > SPACE_INVITE_CAPABILITY.maxTtlSeconds ||
          // A suggested profile is one person's, so only an invitation that
          // admits one identity carries one.
          (body.suggestedProfile !== undefined &&
            (!isInviteProfileSuggestion(body.suggestedProfile) ||
              maxUses !== 1)) ||
          (body.spaceName !== undefined &&
            !isInvitePreviewName(body.spaceName)) ||
          (body.issuerName !== undefined &&
            !isInvitePreviewName(body.issuerName)) ||
          (body.spaceKind !== undefined && !isSpaceKind(body.spaceKind)) ||
          // An addressee names one person too, so only an invitation that
          // admits one identity carries one.
          (body.addressee !== undefined &&
            (!isInviteAddressee(body.addressee) || maxUses !== 1))
        ) return failure("invalid-request");
        const existing = db.prepare(
          "SELECT * FROM space_invites WHERE inviteId = ?",
        ).get<ActiveRow>(body.inviteId);
        if (existing) {
          const held = suggestion(body.inviteId)?.profile;
          const names = previewNames(body.inviteId);
          if (
            existing.issuedBy !== principal ||
            existing.codeVerifier !== body.codeVerifier ||
            existing.access !== body.access || existing.maxUses !== maxUses ||
            existing.ttlSeconds !== body.ttlSeconds ||
            held?.name !== body.suggestedProfile?.name ||
            held?.picture !== body.suggestedProfile?.picture ||
            names?.spaceName !== body.spaceName ||
            names?.issuerName !== body.issuerName ||
            names?.spaceKind !== body.spaceKind ||
            existing.addresseePrincipal !==
              (body.addressee?.principal ?? null) ||
            existing.addresseeProfile !== (body.addressee?.profile ?? null)
          ) return failure("invite-id-unavailable");
          return { result: metadata(existing) };
        }
        if (
          usedCount(body.inviteId) ||
          db.prepare(
            "SELECT inviteId FROM space_invite_rejections WHERE inviteId = ?",
          ).get(body.inviteId)
        ) return failure("invite-id-unavailable");
        const {
          suggestedProfile,
          spaceName,
          issuerName,
          spaceKind,
          addressee,
          ...settings
        } = body;
        const row: ActiveRow = {
          ...settings,
          maxUses,
          issuedBy: principal,
          createdAt: now,
          expiresAt: now + body.ttlSeconds * 1000,
          addresseePrincipal: addressee?.principal ?? null,
          addresseeProfile: addressee?.profile ?? null,
        };
        db.prepare(
          "INSERT INTO space_invites (inviteId, codeVerifier, issuedBy, createdAt, expiresAt, access, maxUses, ttlSeconds, addresseePrincipal, addresseeProfile) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        ).run(
          row.inviteId,
          row.codeVerifier,
          row.issuedBy,
          row.createdAt,
          row.expiresAt,
          row.access,
          row.maxUses,
          row.ttlSeconds,
          row.addresseePrincipal,
          row.addresseeProfile,
        );
        moved = true;
        if (suggestedProfile !== undefined) {
          db.prepare(
            "INSERT INTO space_invite_suggestions VALUES (?, ?, ?, ?, ?)",
          ).run(
            row.inviteId,
            row.issuedBy,
            suggestedProfile.name,
            suggestedProfile.picture ?? null,
            row.expiresAt,
          );
        }
        // Kept for every invitation, names or not: it holds the access,
        // issuer and addressee a redeemer's preview and receipt read once the
        // row is used up.
        db.prepare(
          "INSERT INTO space_invite_previews (inviteId, issuedBy, access, spaceName, issuerName, expiresAt, spaceKind, addresseePrincipal, addresseeProfile) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        ).run(
          row.inviteId,
          row.issuedBy,
          row.access,
          spaceName ?? null,
          issuerName ?? null,
          row.expiresAt,
          spaceKind ?? null,
          row.addresseePrincipal,
          row.addresseeProfile,
        );
        return { result: metadata(row) };
      }
      case "list":
        return {
          result: db.prepare("SELECT * FROM space_invites ORDER BY inviteId")
            .all<ActiveRow>().map(metadata),
        };
      case "receipts": {
        const id = request.body.inviteId;
        if (id !== undefined && !isInviteId(id)) {
          return failure("invalid-request");
        }
        return {
          result: id === undefined
            ? db.prepare(
              "SELECT inviteId, did FROM space_invite_redemptions ORDER BY inviteId,did",
            ).all<InviteRedemption>()
            : db.prepare(
              "SELECT inviteId, did FROM space_invite_redemptions WHERE inviteId = ? ORDER BY did",
            ).all<InviteRedemption>(id),
        };
      }
      case "revoke": {
        if (!isInviteId(request.body.inviteId)) {
          return failure("invalid-request");
        }
        if (remove(request.body.inviteId)) moved = true;
        forgetSuggestion(request.body.inviteId);
        return { result: { revoked: true } as const };
      }
    }
  };
  return runAtomicCommit(engine, (apply) => {
    const outcome = decide(apply);
    return moved
      ? { ...outcome, revision: moveRevision(engine, apply, request.space) }
      : outcome;
  }, { durable: true });
}

/**
 * Applies an invitation operation as {@link applyInvite} does, and returns its
 * result with the commits it made.
 *
 * @throws SpaceInviteError with the code the service refused the operation
 *   with, after the transaction holding its cleanup has committed.
 */
export function executeInvite(
  engine: Engine,
  request: InviteRequest,
): InviteResult {
  const outcome = applyInvite(engine, request);
  if ("failure" in outcome) throw new SpaceInviteError(outcome.failure);
  return outcome;
}

/**
 * Retires every invitation of `space` whose issuer does not hold `OWNER`
 * there, with what each shows a holder, inside the atomic commit the caller
 * has open, whose `apply` this is given. Returns the commit that moved the
 * ledger's revision document on, for the caller to publish once its
 * transaction has landed: `undefined` when it retired no invitation that
 * `list` returns. An issuer who no longer owns the space cannot honor their
 * invitations, and retiring them with the change that took their ownership
 * means that restoring it later brings none back.
 *
 * A commit that can take `OWNER` from someone calls this after applying the
 * access list, so the list and the retirement land together or not at all: a
 * server that stops, or a retirement that cannot be written, leaves the list
 * as it was. A deleted space is left alone, and so is one that has never held
 * an invitation, which gains no invitation table. One that holds invitations
 * gains whichever invitation tables it lacks.
 */
export function retireUnownedInvitesWith(
  engine: Engine,
  apply: Apply,
  space: string,
  now: number,
): AppliedCommit | undefined {
  const db = engine.database;
  if (!holdsInvites(db)) return undefined;
  // A store that holds invitations may lack the tables and columns that
  // came after them: an invitation operation is what completes a store
  // ({@link applyInvite}), and this may run before one does.
  db.exec(TABLES);
  addMissingColumns(db);
  const value = read(engine, { id: aclDocId(space) })?.value;
  if (isDeletionTombstone(value)) return undefined;
  const acl: ACL | null = isACL(value) && hasConcreteOwner(value)
    ? value
    : null;
  const unowned = (issuedBy: string) =>
    acl?.[issuedBy as keyof ACL] !== "OWNER";
  let moved = false;
  for (
    const row of db.prepare(
      "SELECT inviteId, issuedBy, expiresAt FROM space_invites",
    ).all<{ inviteId: string; issuedBy: string; expiresAt: number }>()
  ) {
    if (!unowned(row.issuedBy)) continue;
    // An expired invitation is already gone from `list`.
    if (removeInvite(db, row.inviteId, now) && row.expiresAt > now) {
      moved = true;
    }
    forgetShown(db, row.inviteId);
  }
  // What an invitation shows outlives its row once every use is taken.
  for (
    const table of ["space_invite_suggestions", "space_invite_previews"]
  ) {
    for (
      const row of db.prepare(`SELECT inviteId, issuedBy FROM ${table}`)
        .all<{ inviteId: string; issuedBy: string }>()
    ) {
      if (unowned(row.issuedBy)) forgetShown(db, row.inviteId);
    }
  }
  return moved ? moveRevision(engine, apply, space) : undefined;
}

/**
 * {@link retireUnownedInvitesWith} in a transaction of its own, for an access
 * list that some other commit has already changed: one made through another
 * connection to the store, which this process learns of afterwards. It runs
 * after that commit and not with it, so a process that stops in between
 * leaves the invitations as they were until the access list next changes, or
 * until a redemption retires the one it was sent ({@link applyInvite}). If
 * that next change restores the issuer, their invitations stand.
 */
export function retireUnownedInvites(
  engine: Engine,
  space: string,
  now: number,
): AppliedCommit | undefined {
  // Asked first, so that a space with no invitation takes no write lock.
  if (!holdsInvites(engine.database)) return undefined;
  return runAtomicCommit(
    engine,
    (apply) => retireUnownedInvitesWith(engine, apply, space, now),
    { durable: true },
  );
}

/** Returns whether the store has ever held an invitation. */
function holdsInvites(db: Engine["database"]): boolean {
  return db.prepare(
    "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'space_invites'",
  ).get() !== undefined;
}

/**
 * Helper for {@link applyInvite} and {@link retireUnownedInvitesWith}, which moves
 * the ledger's revision document on by one in a system commit of its own, so
 * that a redemption's grant stays the ACL-only commit INV-12 requires. The
 * commit is the service's and names no principal: a space's history, which
 * every reader of the space may list, would otherwise name whoever's operation
 * moved the ledger, a stranger whose refused redemption retired an invitation
 * among them.
 */
function moveRevision(
  engine: Engine,
  apply: Apply,
  space: string,
): AppliedCommit {
  const held = read(engine, { id: SPACE_INVITES_REVISION_DOC_ID })?.value;
  const value: InviteLedgerRevision = {
    revision: (isPlainObject(held) && typeof held.revision === "number" &&
        Number.isSafeInteger(held.revision)
      ? held.revision
      : 0) + 1,
  };
  return apply({
    sessionId: "invite-service",
    space,
    commitClass: "system",
    commit: {
      localSeq: serverSeq(engine) + 1,
      reads: { confirmed: [], pending: [] },
      operations: [{
        op: "set",
        id: SPACE_INVITES_REVISION_DOC_ID,
        value: { value },
      }],
    },
  });
}
