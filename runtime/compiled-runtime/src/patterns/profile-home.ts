/**
 * Typed client workspace wrapper around `PlanBundleRuntime` and
 * `compilePatternSource()` for `patterns/profile-home.tsx` (`ProfileHome`,
 * `profileFace()`, Loom `VerifiedIdentities`, and `OwnerPrivate` `ShareInbox`).
 */

import type { SplitCfcEngine } from "../cfc/mod.ts";
import { compilePatternSource } from "../compiler/mod.ts";
import {
  type DispatchHandlerInput,
  type DispatchHandlerResult,
  PlanBundleRuntime,
} from "../runtime/mod.ts";
import type {
  PlanBundle,
  ScalarValue,
  TupleStore,
  WorkCounters,
} from "../types.ts";
import type { TrustedChromeVisualState } from "../ui/mod.ts";

/** Trusted surface ID matching `patterns/profile-home.tsx`. */
export const TRUSTED_PROFILE_HOME_SURFACE = "ProfileHome";

/** Alias for `TRUSTED_PROFILE_HOME_SURFACE`. */
export const PROFILE_HOME_SURFACE = TRUSTED_PROFILE_HOME_SURFACE;

/** Trusted action ID matching `patterns/profile-home.tsx`. */
export const TRUSTED_PROFILE_EDIT_ACTION = "EditProfile";

/** Alias for `TRUSTED_PROFILE_EDIT_ACTION`. */
export const PROFILE_EDIT_ACTION = TRUSTED_PROFILE_EDIT_ACTION;

/** Trusted surface ID for `PrivateInbox` recovery (`PrivateInboxRefusalSurface`). */
export const PRIVATE_INBOX_REFUSAL_SURFACE = "PrivateInboxRefusalSurface";

/** Trusted action ID for replacing a refused `PrivateInbox`. */
export const REPLACE_REFUSED_PRIVATE_INBOX_ACTION =
  "ReplaceRefusedPrivateInbox";

/** Integrity atom type tagging Loom-verified external identities. */
export const LOOM_VERIFIED_EXTERNAL_IDENTITY_INTEGRITY =
  "cfc-loom-verified-external-identity";

/** Pre-seeded Alice principal DID across `ProfileHome` and companion spaces. */
export const ALICE_DID = "did:key:z6MkAliceChen";

/** Pre-seeded Bob principal DID across `ProfileHome` and companion spaces. */
export const BOB_DID = "did:key:z6MkBobRivera";

/** Pre-seeded Charlie principal DID across `ProfileHome` and companion spaces. */
export const CHARLIE_DID = "did:key:z6MkCharlieKim";

/** Guest visitor principal DID starting without an initial `#profile`. */
export const VISITOR_DID = "did:key:z6MkGuestVisitor";

/** Loom verifier principal DID authorized to mint external identity claims. */
export const LOOM_VERIFIER_DID = "did:key:z6MkLoomVerifier";

/** Verbatim untrusted TSX source loaded from `patterns/profile-home.tsx`. */
export const PROFILE_HOME_PATTERN_SOURCE = Deno.readTextFileSync(
  new URL("../../patterns/profile-home.tsx", import.meta.url),
);

/** Profile slot names carrying individual `authored-by` integrity claims. */
export type ProfileAuthoredSlot = "name" | "avatar" | "picture" | "bio";

/** Optional `<TrustedSurface>` gesture overrides for negative security tests. */
export interface TrustedProfileGestureOverride {
  /** Override `surfaceId` presented in the attestation. */
  readonly surfaceId?: string;

  /** Override `actionId` presented by the caller. */
  readonly actionId?: string;

  /** Override `planHash` presented in the attestation. */
  readonly planHash?: string;

  /** Override `sourceState` (`"confirmed"` by default). */
  readonly sourceState?: "confirmed" | "optimistic";

  /** Override `guardScope` (`"user"` by default). */
  readonly guardScope?: "space" | "user" | "session";

  /** Override `containsIframe` (`false` by default). */
  readonly containsIframe?: boolean;

  /** Override visual chrome properties (`dwellMs`, `opacity`, etc.). */
  readonly visualState?: Partial<TrustedChromeVisualState>;

  /** Override gesture nonce for replay testing. */
  readonly gestureNonce?: string;

  /** When `true`, skips `<TrustedSurface>` attestation and fails closed. */
  readonly bypassTrustedSurface?: boolean;
}

/** External profile link stored on a `ProfileHome` record. */
export interface ProfileExternalLink {
  /** Link record primary key. */
  readonly id: string;

  /** Display label for the external link. */
  readonly label: string;

  /** Validated `http(s)://` destination URL. */
  readonly url: string;
}

/** Alias for `ProfileExternalLink`. */
export type ExternalLink = ProfileExternalLink;

/** Loom-verified external identity claim attached to a `ProfileHome`. */
export interface VerifiedExternalIdentity {
  /** Identity provider claim type (e.g. `"github.login"`). */
  readonly type: string;

  /** Verified external handle or identifier. */
  readonly value: string;

  /** ISO-8601 verification timestamp. */
  readonly verifiedAt: string;

  /** DID of the Loom verifier principal that minted the claim. */
  readonly issuerDid: string;
}

/** Alias for `VerifiedExternalIdentity`. */
export type VerifiedIdentity = VerifiedExternalIdentity;

/** Private share-offer item delivered into a user's isolated `ShareInbox`. */
export interface ShareInboxOffer {
  /** Offer primary key. */
  readonly id: string;

  /** Offer category. */
  readonly kind: "fabrichat-room-offer" | "piece-share" | "topic-invite";

  /** Human-readable offer summary. */
  readonly title: string;

  /** Target resource identifier. */
  readonly resourceId: string;

  /** Sender principal DID verified against `callerDid` inside `.wasm`. */
  readonly fromPrincipalDid: string;

  /** Recipient principal DID owning the `OwnerPrivate` `.uhot` partition. */
  readonly toPrincipalDid: string;

  /** Lifecycle state of the offer. */
  readonly status: "pending" | "accepted" | "dismissed";

  /** ISO-8601 delivery timestamp. */
  readonly deliveredAt: string;

  /** Optional target FabriChat room ID. */
  readonly roomId?: string;
}

/** Alias for `ShareInboxOffer`. */
export type InboxOffer = ShareInboxOffer;

/**
 * Canonical `profileFace` union matching
 * `patterns/system/profile-face/profile-face.ts`.
 */
export type ProfileFace =
  | { readonly picture: Uint8Array }
  | { readonly avatar: string }
  | Record<PropertyKey, never>;

/** Face projection returned by `profileFace()`, honoring per-slot `authored-by`. */
export interface ProfileFaceView {
  /** Profile record identifier (`principalDid` for default `#profile`). */
  readonly profileId: string;

  /** Principal DID extracted from the kernel `represents-principal` atom. */
  readonly principalDid: string;

  /** Profile display name. */
  readonly name: string;

  /** Owner-authored picture bytes when verified by `PlanBundleRuntime`. */
  readonly picture?: Uint8Array;

  /** Owner-authored avatar string when verified by `PlanBundleRuntime`. */
  readonly avatar: string | undefined;

  /** Exact `{ picture } | { avatar } | {}` union matching `profile-face.ts`. */
  readonly face: ProfileFace;

  /** Whether an owner-authored `picture` or `avatar` satisfied `profileFace`. */
  readonly writerVerified: boolean;
}

/** Full materialized `ProfileHome` record. */
export interface ProfileHomeRecord {
  /** Profile cell identifier (`principalDid` for primary `#profile`). */
  readonly profileId: string;

  /** Owner principal DID. */
  readonly principalDid: string;

  /** Display name. */
  readonly name: string;

  /** Fallback emoji or text avatar. */
  readonly avatar: string;

  /** Optional uploaded picture bytes. */
  readonly picture?: Uint8Array;

  /** Profile bio text. */
  readonly bio: string;

  /** Whether the principal holds `TeamEng` clearance. */
  readonly hasTeamEngClearance: boolean;

  /** Validated external `http(s)://` links. */
  readonly externalLinks: readonly ProfileExternalLink[];

  /** Loom-verified external identities. */
  readonly verifiedIdentities: readonly VerifiedExternalIdentity[];

  /** Most recent writer principal DID recorded on the profile row. */
  readonly writerPrincipalDid: string;

  /** ISO-8601 timestamp of the latest profile mutation. */
  readonly updatedAt: string;
}

/** Alias for `ProfileHomeRecord`. */
export type ProfileRecord = ProfileHomeRecord;

const SLOT_NAME = 2;
const SLOT_AVATAR = 3;
const SLOT_PICTURE = 4;
const SLOT_BIO = 5;
const SLOT_WRITER_DID = 7;

/** Helper for `writtenPrincipalOfSlot()`, which maps slot names to indices. */
function slotIndexForAuthoredField(slot: ProfileAuthoredSlot): number {
  switch (slot) {
    case "name":
      return SLOT_NAME;
    case "avatar":
      return SLOT_AVATAR;
    case "picture":
      return SLOT_PICTURE;
    case "bio":
      return SLOT_BIO;
  }
}

/** Helper for reading a string field from a projected view record. */
function recStr(
  record: Readonly<Record<string, ScalarValue>>,
  key: string,
): string {
  const val = record[key];
  return typeof val === "string" ? val : "";
}

/** Helper for reading an optional non-empty string field from a view record. */
function recOptStr(
  record: Readonly<Record<string, ScalarValue>>,
  key: string,
): string | undefined {
  const val = record[key];
  return typeof val === "string" && val.length > 0 ? val : undefined;
}

/** Helper for reading an optional non-empty `Uint8Array` from a view record. */
function recOptBytes(
  record: Readonly<Record<string, ScalarValue>>,
  key: string,
): Uint8Array | undefined {
  const val = record[key];
  return val instanceof Uint8Array && val.byteLength > 0 ? val : undefined;
}

/** Helper for reading a boolean field from a projected view record. */
function recBool(
  record: Readonly<Record<string, ScalarValue>>,
  key: string,
): boolean {
  return record[key] === true;
}

/** Helper for narrowing a stored offer `kind` tag. */
function toOfferKind(value: string): ShareInboxOffer["kind"] {
  if (
    value === "fabrichat-room-offer" ||
    value === "piece-share" ||
    value === "topic-invite"
  ) {
    return value;
  }
  return "piece-share";
}

/** Helper for narrowing a stored offer `status` tag. */
function toOfferStatus(value: string): ShareInboxOffer["status"] {
  if (value === "accepted" || value === "dismissed") {
    return value;
  }
  return "pending";
}

/** Helper for parsing the trailing integer sequence from `prefix-N` IDs. */
function parsePrefixedSeq(id: string, prefix: string): number {
  if (!id.startsWith(prefix)) {
    return 0;
  }
  const parsed = Number.parseInt(id.slice(prefix.length), 10);
  return Number.isFinite(parsed) && parsed > 0 ? parsed : 0;
}

/**
 * Typed client workspace driving `patterns/profile-home.tsx` exclusively
 * through `PlanBundleRuntime`.
 */
export class CompiledProfileWorkspace {
  readonly #runtime: PlanBundleRuntime;
  readonly #listeners = new Set<(principalDid: string) => void>();
  #clockMs = 1_765_100_000_000;
  #offerSeq = 1;
  #linkSeq = 1;
  #verifiedIdSeq = 1;

  /** Constructs an instance wrapping a verified `PlanBundleRuntime`. */
  constructor(runtime: PlanBundleRuntime) {
    this.#runtime = runtime;
    this.#runtime.acquireViewLease("profileFaces");
    this.#runtime.acquireViewLease("externalLinksView");
    this.#runtime.acquireViewLease("verifiedIdentitiesView");
    if (this.#runtime.tupleStore.headSeq() > 0) {
      this.#hydrateCountersFromRuntime();
    } else {
      this.#seedInitialProfiles();
    }
  }

  //
  // Instance members
  //

  /** Underlying `PlanBundleRuntime` connected as `"#profile"` companion space. */
  get runtime(): PlanBundleRuntime {
    return this.#runtime;
  }

  /** Compiled `PlanBundle` produced from `PROFILE_HOME_PATTERN_SOURCE`. */
  get planBundle(): PlanBundle {
    return this.#runtime.bundle;
  }

  /** Backing `TupleStore` for cross-space and sequence metrics inspection. */
  get tupleStore(): TupleStore {
    return this.#runtime.tupleStore;
  }

  /** Backing `SplitCfcEngine` for clearance and integrity inspection. */
  get cfcEngine(): SplitCfcEngine {
    return this.#runtime.cfcEngine;
  }

  /** Releases the underlying runtime and SQLite handle cleanly. */
  close(): void {
    this.#runtime.close();
  }

  /** Verifies every emitted `TypedSsaFunction` via `PlanBundleRuntime`. */
  verifyCompiledFunctions(): boolean {
    return this.#runtime.verifyBundleFunctions();
  }

  /** Registers a listener fired whenever any profile is created or edited. */
  onProfileChange(listener: (principalDid: string) => void): () => void {
    this.#listeners.add(listener);
    return () => {
      this.#listeners.delete(listener);
    };
  }

  /**
   * Returns the kernel-attested `represents-principal` DID for a profile row,
   * or `undefined` when absent or unverified.
   */
  profileOwnerOf(profileIdOrPrincipalDid: string): string | undefined {
    return this.#runtime.representedPrincipalOf(
      "profiles",
      profileIdOrPrincipalDid,
    ) ??
      this.#runtime.representedPrincipalOf(
        "unverifiedProfiles",
        profileIdOrPrincipalDid,
      );
  }

  /**
   * Returns the kernel-attested `authored-by` principal DID for an individual
   * profile slot (`name`, `avatar`, `picture`, or `bio`).
   */
  writtenPrincipalOfSlot(
    profileIdOrPrincipalDid: string,
    slot: ProfileAuthoredSlot,
  ): string | undefined {
    const slotId = slotIndexForAuthoredField(slot);
    return this.#runtime.authoredPrincipalOf(
      "profiles",
      profileIdOrPrincipalDid,
      slotId,
    ) ??
      this.#runtime.authoredPrincipalOf(
        "unverifiedProfiles",
        profileIdOrPrincipalDid,
        slotId,
      );
  }

  /**
   * Resolves a profile by `profileId` (which equals `principalDid` for a user's
   * default `#profile`), returning `undefined` until created.
   */
  wishProfile(profileIdOrPrincipalDid: string): ProfileHomeRecord | undefined {
    const viewRes = this.#runtime.queryView("profileFaces", {
      lookupKey: profileIdOrPrincipalDid,
    });
    const baseRec = viewRes.records[0] ??
      this.#runtime.getProjectedTuple(
        "unverifiedProfiles",
        profileIdOrPrincipalDid,
      )?.record;
    if (baseRec === undefined) {
      return undefined;
    }
    return this.#materializeProfileRecord(baseRec);
  }

  /** Lists all materialized primary (and optional secondary) profiles. */
  listProfiles(options?: {
    readonly includeSecondary?: boolean;
  }): readonly ProfileHomeRecord[] {
    const viewRes = this.#runtime.queryView("profileFaces");
    const sorted = [...viewRes.records].sort((a, b) =>
      recStr(a, "profileId").localeCompare(recStr(b, "profileId"))
    );
    const out: ProfileHomeRecord[] = [];
    for (const rec of sorted) {
      const profileId = recStr(rec, "profileId");
      const ownerDid = recStr(rec, "principalDid");
      if (!options?.includeSecondary && profileId !== ownerDid) {
        continue;
      }
      out.push(this.#materializeProfileRecord(rec));
    }
    return out;
  }

  /**
   * Projects `profileFace()` using `PlanBundleRuntime`'s
   * `verifyOwnerSlotIntegrity: true` (`ownerColumn: "principalDid"`), so any
   * `picture` or `avatar` slot lacking `authored-by(principalDid)` is
   * automatically redacted to `null` by `PlanBundleRuntime`.
   */
  profileFace(profileIdOrPrincipalDid: string): ProfileFaceView | undefined {
    const verifiedRes = this.#runtime.queryView("profileFaces", {
      lookupKey: profileIdOrPrincipalDid,
      verifyOwnerSlotIntegrity: true,
    });
    const verifiedRec = verifiedRes.records[0];
    if (verifiedRec === undefined) {
      const unverified = this.#runtime.getProjectedTuple(
        "unverifiedProfiles",
        profileIdOrPrincipalDid,
      );
      if (unverified === undefined) {
        return undefined;
      }
      return {
        profileId: recStr(unverified.record, "profileId"),
        principalDid: "",
        name: recStr(unverified.record, "name"),
        avatar: undefined,
        face: {},
        writerVerified: false,
      };
    }

    const profileId = recStr(verifiedRec, "profileId");
    const ownerDid = this.profileOwnerOf(profileId);
    const rawRec = this.#runtime.getProjectedTuple("profiles", profileId)
      ?.record;
    const displayName = recOptStr(verifiedRec, "name") ??
      (rawRec !== undefined ? recStr(rawRec, "name") : "");

    if (ownerDid === undefined) {
      return {
        profileId,
        principalDid: "",
        name: displayName,
        avatar: undefined,
        face: {},
        writerVerified: false,
      };
    }

    const verifiedPicture = recOptBytes(verifiedRec, "picture");
    const rawAvatar = verifiedRec.avatar;
    const verifiedAvatar =
      typeof rawAvatar === "string" && rawAvatar.trim() !== ""
        ? rawAvatar
        : undefined;

    if (verifiedPicture !== undefined) {
      return {
        profileId,
        principalDid: ownerDid,
        name: displayName,
        picture: verifiedPicture,
        avatar: verifiedAvatar,
        face: { picture: verifiedPicture },
        writerVerified: true,
      };
    }

    if (verifiedAvatar !== undefined) {
      return {
        profileId,
        principalDid: ownerDid,
        name: displayName,
        avatar: verifiedAvatar,
        face: { avatar: verifiedAvatar },
        writerVerified: true,
      };
    }

    return {
      profileId,
      principalDid: ownerDid,
      name: displayName,
      avatar: undefined,
      face: {},
      writerVerified: false,
    };
  }

  /** Returns whether `principalDid` holds `TeamEng` clearance. */
  hasTeamEngClearance(principalDid: string): boolean {
    const res = this.#runtime.queryView("profileFaces", {
      lookupKey: principalDid,
    });
    const rec = res.records[0];
    return rec !== undefined ? recBool(rec, "hasTeamEngClearance") : false;
  }

  /**
   * Creates a primary or secondary profile through the `.wasm` `createProfile`
   * handler in `PlanBundleRuntime`.
   */
  createProfile(input: {
    readonly principalDid: string;
    readonly profileId?: string;
    readonly name: string;
    readonly avatar: string;
    readonly picture?: Uint8Array;
    readonly bio?: string;
    readonly hasTeamEngClearance?: boolean;
  }): ProfileHomeRecord {
    const res = this.#dispatch("createProfile", {
      callerDid: input.principalDid,
      nowMs: this.#nextClockMs(),
      args: {
        principalDid: input.principalDid,
        profileId: input.profileId ?? null,
        name: input.name,
        avatar: input.avatar,
        picture: input.picture ?? null,
        bio: input.bio ?? "",
        hasTeamEngClearance: input.hasTeamEngClearance ?? false,
      },
    });
    const createdProfileId = typeof res.returnValue === "string"
      ? res.returnValue
      : (input.profileId ?? input.principalDid).trim();
    this.#emitChange(input.principalDid);
    const created = this.wishProfile(createdProfileId);
    if (created === undefined) {
      throw new Error(`Failed to materialize profile ${createdProfileId}`);
    }
    return created;
  }

  /**
   * Creates an unverified profile fixture (`stampRepresentsCaller: false`)
   * through `.wasm` `stageUnverifiedProfileForTesting` so tests can verify
   * downstream patterns reject forged profile handles.
   */
  createForgedUnverifiedProfileForTesting(input: {
    readonly profileId: string;
    readonly claimedPrincipalDid: string;
    readonly actorDid: string;
    readonly name: string;
    readonly avatar: string;
  }): ProfileHomeRecord {
    this.#dispatch("stageUnverifiedProfileForTesting", {
      callerDid: input.actorDid,
      nowMs: this.#nextClockMs(),
      args: {
        profileId: input.profileId,
        claimedPrincipalDid: input.claimedPrincipalDid,
        name: input.name,
        avatar: input.avatar,
      },
    });
    const staged = this.wishProfile(input.profileId);
    if (staged === undefined) {
      throw new Error(
        `Failed to materialize unverified profile ${input.profileId}`,
      );
    }
    return staged;
  }

  /**
   * Edits one or more fields on an owned profile via the `<TrustedSurface>`
   * `.wasm` `editProfile` handler.
   */
  editProfile(
    input: {
      readonly actorDid: string;
      readonly profileIdOrOwnerDid?: string;
      readonly name?: string;
      readonly avatar?: string;
      readonly picture?: Uint8Array | null;
      readonly bio?: string;
      readonly gesture?: TrustedProfileGestureOverride;
    },
    counters?: WorkCounters,
  ): ProfileHomeRecord {
    const refKey = input.profileIdOrOwnerDid ?? input.actorDid;
    const existing = this.wishProfile(refKey);
    const ownerDid = existing?.principalDid ?? refKey;
    const profileId = existing?.profileId ?? refKey;

    this.#dispatch("editProfile", {
      callerDid: input.actorDid,
      nowMs: this.#nextClockMs(),
      args: {
        ownerDid,
        profileId,
        name: input.name ?? null,
        avatar: input.avatar ?? null,
        picture: input.picture instanceof Uint8Array ? input.picture : null,
        clearPicture: input.picture === null,
        bio: input.bio ?? null,
      },
      gestureOverride: input.gesture,
      counters,
    });
    this.#emitChange(ownerDid);
    const updated = this.wishProfile(profileId);
    if (updated === undefined) {
      throw new Error(`No ProfileHome exists for ${profileId}`);
    }
    return updated;
  }

  /** Updates profile `name` via the `.wasm` `editProfile` handler. */
  setName(
    actorDid: string,
    profileIdOrOwnerDid: string,
    name: string,
    counters?: WorkCounters,
  ): ProfileHomeRecord {
    return this.editProfile(
      { actorDid, profileIdOrOwnerDid, name },
      counters,
    );
  }

  /** Updates profile `avatar` via the `.wasm` `editProfile` handler. */
  setAvatar(
    actorDid: string,
    profileIdOrOwnerDid: string,
    avatar: string,
    counters?: WorkCounters,
  ): ProfileHomeRecord {
    return this.editProfile(
      { actorDid, profileIdOrOwnerDid, avatar },
      counters,
    );
  }

  /** Updates profile `picture` bytes via the `.wasm` `editProfile` handler. */
  setPicture(
    actorDid: string,
    profileIdOrOwnerDid: string,
    picture: Uint8Array | undefined,
    counters?: WorkCounters,
  ): ProfileHomeRecord {
    return this.editProfile(
      {
        actorDid,
        profileIdOrOwnerDid,
        picture: picture ?? null,
      },
      counters,
    );
  }

  /** Updates profile `bio` via the `.wasm` `editProfile` handler. */
  setBio(
    actorDid: string,
    profileIdOrOwnerDid: string,
    bio: string,
    counters?: WorkCounters,
  ): ProfileHomeRecord {
    return this.editProfile(
      { actorDid, profileIdOrOwnerDid, bio },
      counters,
    );
  }

  /** Adds a validated `http(s)://` external link via `.wasm` `addExternalLink`. */
  addExternalLink(
    actorDid: string,
    ownerDid: string,
    label: string,
    url: string,
  ): ProfileExternalLink {
    const id = `link-${this.#linkSeq++}`;
    this.#dispatch("addExternalLink", {
      callerDid: actorDid,
      nowMs: this.#nextClockMs(),
      args: {
        ownerDid,
        linkId: id,
        label,
        url,
      },
    });
    this.#emitChange(ownerDid);
    const created = this.#runtime.getProjectedTuple("externalLinks", id);
    return {
      id,
      label: created !== undefined
        ? recStr(created.record, "label")
        : (label.trim() || url.trim()),
      url: created !== undefined ? recStr(created.record, "url") : url.trim(),
    };
  }

  /** Removes an owner-protected external link via `.wasm` `removeExternalLink`. */
  removeExternalLink(
    actorDid: string,
    ownerDid: string,
    linkId: string,
  ): boolean {
    const res = this.#dispatch("removeExternalLink", {
      callerDid: actorDid,
      nowMs: this.#nextClockMs(),
      args: {
        ownerDid,
        linkId,
      },
    });
    if (res.returnValue === true) {
      this.#emitChange(ownerDid);
      return true;
    }
    return false;
  }

  /**
   * Attaches a Loom-verified external identity claim via `.wasm`
   * `attachVerifiedIdentity` (`requiredIntegFloor` enforced by
   * `PlanBundleRuntime`).
   */
  addVerifiedIdentity(input: {
    readonly actorDid: string;
    readonly ownerDid: string;
    readonly type: string;
    readonly value: string;
    readonly verifiedAt?: string;
    readonly carryLoomIntegrity?: boolean;
  }): VerifiedExternalIdentity {
    const id = `vid-${this.#verifiedIdSeq++}`;
    const callerIntegAtoms = input.carryLoomIntegrity === true &&
        input.actorDid === LOOM_VERIFIER_DID
      ? [LOOM_VERIFIED_EXTERNAL_IDENTITY_INTEGRITY]
      : [];
    this.#dispatch("attachVerifiedIdentity", {
      callerDid: input.actorDid,
      nowMs: this.#nextClockMs(),
      callerIntegAtoms,
      args: {
        identityId: id,
        ownerDid: input.ownerDid,
        claimType: input.type,
        claimValue: input.value,
        verifiedAt: input.verifiedAt ?? null,
      },
    });
    this.#emitChange(input.ownerDid);
    const stored = this.#runtime.getProjectedTuple("verifiedIdentities", id);
    return {
      type: stored !== undefined
        ? recStr(stored.record, "type")
        : input.type.trim(),
      value: stored !== undefined
        ? recStr(stored.record, "value")
        : input.value.trim(),
      verifiedAt: stored !== undefined
        ? recStr(stored.record, "verifiedAt")
        : (input.verifiedAt ?? new Date(this.#clockMs).toISOString()),
      issuerDid: input.actorDid,
    };
  }

  /** Alias for `addVerifiedIdentity()`. */
  attachVerifiedIdentity(input: {
    readonly actorDid: string;
    readonly ownerDid: string;
    readonly type: string;
    readonly value: string;
    readonly verifiedAt?: string;
    readonly carryLoomIntegrity?: boolean;
  }): VerifiedExternalIdentity {
    return this.addVerifiedIdentity(input);
  }

  /**
   * Exercises a foreign `avatar` write: refused by `PlanBundleRuntime`
   * `OwnerProtectedProfileWrite` unless `allowTamperedRecordForFaceTest`
   * explicitly seeds a mixed-authorship fixture via `seedTuples()` to test
   * `profileFace()` `verifyOwnerSlotIntegrity`.
   */
  attemptForeignFaceWrite(input: {
    readonly actorDid: string;
    readonly ownerDid: string;
    readonly avatar: string;
    readonly allowTamperedRecordForFaceTest?: boolean;
  }): { readonly permitted: boolean; readonly reason?: string } {
    if (!input.allowTamperedRecordForFaceTest) {
      try {
        this.editProfile({
          actorDid: input.actorDid,
          profileIdOrOwnerDid: input.ownerDid,
          avatar: input.avatar,
        });
        return { permitted: true };
      } catch (err) {
        return {
          permitted: false,
          reason: err instanceof Error ? err.message : String(err),
        };
      }
    }

    const existing = this.wishProfile(input.ownerDid);
    if (existing === undefined) {
      throw new Error(`No ProfileHome exists for ${input.ownerDid}`);
    }
    this.#seedMixedAuthorshipProfile({
      existing,
      avatar: input.avatar,
      picture: existing.picture,
      tamperedSlot: SLOT_AVATAR,
      foreignActorDid: input.actorDid,
    });
    this.#emitChange(input.ownerDid);
    return { permitted: true };
  }

  /** Alias for `attemptForeignFaceWrite()`. */
  attemptSpoofWrite(input: {
    readonly actorDid: string;
    readonly ownerDid: string;
    readonly avatar: string;
    readonly allowTamperedRecordForFaceTest?: boolean;
  }): { readonly permitted: boolean; readonly reason?: string } {
    return this.attemptForeignFaceWrite(input);
  }

  /** Alias for `attemptForeignFaceWrite()`. */
  spoofProfileWrite(input: {
    readonly actorDid: string;
    readonly ownerDid: string;
    readonly avatar: string;
    readonly allowTamperedRecordForFaceTest?: boolean;
  }): { readonly permitted: boolean; readonly reason?: string } {
    return this.attemptForeignFaceWrite(input);
  }

  /**
   * Exercises a foreign `picture` write: refused by `PlanBundleRuntime`
   * `OwnerProtectedProfileWrite` unless `allowTamperedRecordForFaceTest`
   * seeds a mixed-authorship fixture to test `profileFace()` fallback to the
   * owner-authored `avatar`.
   */
  attemptForeignPictureWrite(input: {
    readonly actorDid: string;
    readonly ownerDid: string;
    readonly picture: Uint8Array;
    readonly allowTamperedRecordForFaceTest?: boolean;
  }): { readonly permitted: boolean; readonly reason?: string } {
    if (!input.allowTamperedRecordForFaceTest) {
      try {
        this.editProfile({
          actorDid: input.actorDid,
          profileIdOrOwnerDid: input.ownerDid,
          picture: input.picture,
        });
        return { permitted: true };
      } catch (err) {
        return {
          permitted: false,
          reason: err instanceof Error ? err.message : String(err),
        };
      }
    }

    const existing = this.wishProfile(input.ownerDid);
    if (existing === undefined) {
      throw new Error(`No ProfileHome exists for ${input.ownerDid}`);
    }
    this.#seedMixedAuthorshipProfile({
      existing,
      avatar: existing.avatar,
      picture: input.picture,
      tamperedSlot: SLOT_PICTURE,
      foreignActorDid: input.actorDid,
    });
    this.#emitChange(input.ownerDid);
    return { permitted: true };
  }

  /**
   * Delivers a private offer into `toPrincipalDid`'s `OwnerPrivate` `.uhot`
   * partition via `.wasm` `sendInboxOffer`.
   */
  deliverOffer(input: {
    readonly actorPrincipalDid?: string;
    readonly fromPrincipalDid: string;
    readonly toPrincipalDid: string;
    readonly kind: ShareInboxOffer["kind"];
    readonly title: string;
    readonly resourceId: string;
    readonly roomId?: string;
  }): ShareInboxOffer {
    const callerDid = input.actorPrincipalDid ?? input.fromPrincipalDid;
    const id = `offer-${this.#offerSeq++}`;
    const nowMs = this.#nextClockMs();
    this.#dispatch("sendInboxOffer", {
      callerDid,
      nowMs,
      args: {
        offerId: id,
        fromPrincipalDid: input.fromPrincipalDid,
        toPrincipalDid: input.toPrincipalDid,
        kind: input.kind,
        title: input.title,
        resourceId: input.resourceId,
        roomId: input.roomId ?? null,
      },
    });
    return {
      id,
      kind: input.kind,
      title: input.title,
      resourceId: input.resourceId,
      fromPrincipalDid: input.fromPrincipalDid,
      toPrincipalDid: input.toPrincipalDid,
      status: "pending",
      deliveredAt: new Date(nowMs).toISOString(),
      ...(input.roomId !== undefined ? { roomId: input.roomId } : {}),
    };
  }

  /** Alias for `deliverOffer()`. */
  sendInboxOffer(input: {
    readonly actorPrincipalDid?: string;
    readonly fromPrincipalDid: string;
    readonly toPrincipalDid: string;
    readonly kind: ShareInboxOffer["kind"];
    readonly title: string;
    readonly resourceId: string;
    readonly roomId?: string;
  }): ShareInboxOffer {
    return this.deliverOffer(input);
  }

  /**
   * Reads offers from `targetInboxOwnerDid ?? viewerDid`'s `OwnerPrivate`
   * `.uhot` partition via `PlanBundleRuntime.queryView("inboxView")`.
   */
  listInboxOffers(
    viewerDid: string,
    options?: { readonly targetInboxOwnerDid?: string },
  ): readonly ShareInboxOffer[] {
    const targetOwnerDid = options?.targetInboxOwnerDid ?? viewerDid;
    const viewRes = this.#runtime.queryView("inboxView", {
      viewerDid,
      includeUserPartitionDid: targetOwnerDid,
    });
    if (viewRes.status === "refused") {
      throw new Error(
        `CFC_BOUNDARY_REFUSED: PrivateInbox for ${targetOwnerDid} is OwnerPrivate and cannot flow to ${viewerDid} (${
          viewRes.reason ?? "USER_PARTITION_ISOLATION_VIOLATION"
        })`,
      );
    }

    const out: ShareInboxOffer[] = [];
    for (const rec of viewRes.records) {
      if (recStr(rec, "toPrincipalDid") !== targetOwnerDid) {
        continue;
      }
      const roomId = recOptStr(rec, "roomId");
      out.push({
        id: recStr(rec, "id"),
        kind: toOfferKind(recStr(rec, "kind")),
        title: recStr(rec, "title"),
        resourceId: recStr(rec, "resourceId"),
        fromPrincipalDid: recStr(rec, "fromPrincipalDid"),
        toPrincipalDid: recStr(rec, "toPrincipalDid"),
        status: toOfferStatus(recStr(rec, "status")),
        deliveredAt: recStr(rec, "deliveredAt"),
        ...(roomId !== undefined ? { roomId } : {}),
      });
    }
    return out.sort((a, b) => a.id.localeCompare(b.id));
  }

  /** Accepts an offer in `viewerDid`'s `OwnerPrivate` inbox via `.wasm`. */
  acceptOffer(viewerDid: string, offerId: string): ShareInboxOffer {
    this.#dispatch("acceptInboxOffer", {
      callerDid: viewerDid,
      nowMs: this.#nextClockMs(),
      args: { offerId },
    });
    const updated = this.listInboxOffers(viewerDid).find((o) =>
      o.id === offerId
    );
    if (updated === undefined) {
      throw new Error(`Inbox offer ${offerId} not found for ${viewerDid}`);
    }
    return updated;
  }

  /** Alias for `acceptOffer()`. */
  acceptInboxOffer(viewerDid: string, offerId: string): ShareInboxOffer {
    return this.acceptOffer(viewerDid, offerId);
  }

  /** Dismisses an offer in `viewerDid`'s `OwnerPrivate` inbox via `.wasm`. */
  dismissOffer(viewerDid: string, offerId: string): ShareInboxOffer {
    this.#dispatch("dismissInboxOffer", {
      callerDid: viewerDid,
      nowMs: this.#nextClockMs(),
      args: { offerId },
    });
    const updated = this.listInboxOffers(viewerDid).find((o) =>
      o.id === offerId
    );
    if (updated === undefined) {
      throw new Error(`Inbox offer ${offerId} not found for ${viewerDid}`);
    }
    return updated;
  }

  /** Alias for `dismissOffer()`. */
  dismissInboxOffer(viewerDid: string, offerId: string): ShareInboxOffer {
    return this.dismissOffer(viewerDid, offerId);
  }

  /**
   * Replaces a refused `PrivateInbox` for `actorDid` via the `<TrustedSurface>`
   * `.wasm` `replaceRefusedPrivateInbox` handler.
   */
  replaceRefusedPrivateInbox(input: {
    readonly actorDid: string;
    readonly gesture?: TrustedProfileGestureOverride;
  }): { readonly replaced: boolean; readonly verificationLatencyUs: number } {
    const existingIds = this.listInboxOffers(input.actorDid).map((o) => o.id);
    const res = this.#dispatch("replaceRefusedPrivateInbox", {
      callerDid: input.actorDid,
      nowMs: this.#nextClockMs(),
      args: {
        offerIdsNl: existingIds.length > 0 ? existingIds.join("\n") : null,
      },
      gestureOverride: input.gesture,
    });
    return {
      replaced: true,
      verificationLatencyUs: res.wasmExecUs,
    };
  }

  /**
   * Attests an owner profile edit via the `<TrustedSurface>` `.wasm`
   * `verifyOwnerEdit` handler in `PlanBundleRuntime`.
   */
  verifyOwnerEditGesture(
    actorDid: string,
    ownerDid: string,
    gesture?: TrustedProfileGestureOverride,
  ): {
    readonly ok: boolean;
    readonly elapsedUs: number;
  } {
    const res = this.#dispatch("verifyOwnerEdit", {
      callerDid: actorDid,
      nowMs: this.#nextClockMs(),
      args: { ownerDid },
      gestureOverride: gesture,
    });
    return {
      ok: true,
      elapsedUs: res.wasmExecUs,
    };
  }

  /**
   * Helper for all mutations, which dispatches `handlerName` through
   * `PlanBundleRuntime` and annotates `CFC_OWNER_PROTECTED_WRITE` refusals with
   * `OwnerProtectedProfileWrite`.
   */
  #dispatch(
    handlerName: string,
    input: DispatchHandlerInput,
  ): DispatchHandlerResult {
    try {
      return this.#runtime.dispatchHandler(handlerName, input);
    } catch (err) {
      if (
        err instanceof Error &&
        err.message.includes("CFC_OWNER_PROTECTED_WRITE") &&
        !err.message.includes("OwnerProtectedProfileWrite")
      ) {
        throw new Error(`OwnerProtectedProfileWrite: ${err.message}`);
      }
      throw err;
    }
  }

  /** Helper for `wishProfile()` and `listProfiles()`, which joins child views. */
  #materializeProfileRecord(
    baseRec: Readonly<Record<string, ScalarValue>>,
  ): ProfileHomeRecord {
    const ownerPrincipalDid = recStr(baseRec, "principalDid");
    const linksRes = this.#runtime.queryView("externalLinksView");
    const externalLinks: ProfileExternalLink[] = linksRes.records
      .filter((r) => recStr(r, "ownerDid") === ownerPrincipalDid)
      .map((r) => ({
        id: recStr(r, "id"),
        label: recStr(r, "label"),
        url: recStr(r, "url"),
      }))
      .sort((a, b) => a.id.localeCompare(b.id));

    const verifiedRes = this.#runtime.queryView("verifiedIdentitiesView");
    const verifiedIdentities: VerifiedExternalIdentity[] = verifiedRes.records
      .filter((r) => recStr(r, "ownerDid") === ownerPrincipalDid)
      .map((r) => ({
        type: recStr(r, "type"),
        value: recStr(r, "value"),
        verifiedAt: recStr(r, "verifiedAt"),
        issuerDid: recStr(r, "issuerDid"),
      }));

    const picture = recOptBytes(baseRec, "picture");
    return {
      profileId: recStr(baseRec, "profileId"),
      principalDid: ownerPrincipalDid,
      name: recStr(baseRec, "name"),
      avatar: recStr(baseRec, "avatar"),
      ...(picture !== undefined ? { picture } : {}),
      bio: recStr(baseRec, "bio"),
      hasTeamEngClearance: recBool(baseRec, "hasTeamEngClearance"),
      externalLinks,
      verifiedIdentities,
      writerPrincipalDid: recStr(baseRec, "writerPrincipalDid"),
      updatedAt: recStr(baseRec, "updatedAt"),
    };
  }

  /**
   * Helper for `allowTamperedRecordForFaceTest` negative tests, which seeds a
   * mixed-authorship row via `PlanBundleRuntime.seedTuples()`.
   */
  #seedMixedAuthorshipProfile(input: {
    readonly existing: ProfileHomeRecord;
    readonly avatar: string;
    readonly picture: Uint8Array | undefined;
    readonly tamperedSlot: number;
    readonly foreignActorDid: string;
  }): void {
    const profileId = input.existing.profileId;
    const ownerDid = input.existing.principalDid;
    const slotAuthorDids: Record<number, string> = {};
    for (
      const slotIdx of [
        SLOT_NAME,
        SLOT_AVATAR,
        SLOT_PICTURE,
        SLOT_BIO,
        SLOT_WRITER_DID,
      ]
    ) {
      const prevAuthor = this.#runtime.authoredPrincipalOf(
        "profiles",
        profileId,
        slotIdx,
      );
      if (prevAuthor !== undefined && prevAuthor !== ownerDid) {
        slotAuthorDids[slotIdx] = prevAuthor;
      }
    }
    slotAuthorDids[input.tamperedSlot] = input.foreignActorDid;
    slotAuthorDids[SLOT_WRITER_DID] = input.foreignActorDid;

    const nowMs = this.#nextClockMs();
    this.#runtime.seedTuples([
      {
        relation: "profiles",
        primaryKey: profileId,
        values: {
          profileId,
          principalDid: ownerDid,
          name: input.existing.name,
          avatar: input.avatar,
          picture: input.picture ?? null,
          bio: input.existing.bio,
          hasTeamEngClearance: input.existing.hasTeamEngClearance,
          writerPrincipalDid: input.foreignActorDid,
          updatedAt: new Date(nowMs).toISOString(),
        },
        actorDid: ownerDid,
        slotAuthorDids,
        nowMs,
      },
    ]);
  }

  /** Helper advancing the deterministic workspace timestamp by 1 second. */
  #nextClockMs(): number {
    const current = this.#clockMs;
    this.#clockMs += 1_000;
    return current;
  }

  /** Helper notifying subscribed profile-change listeners. */
  #emitChange(principalDid: string): void {
    for (const listener of this.#listeners) {
      listener(principalDid);
    }
  }

  /** Helper restoring ID sequence counters when reopening an on-disk store. */
  #hydrateCountersFromRuntime(): void {
    for (const row of this.#runtime.scanProjectedRelation("externalLinks")) {
      const seq = parsePrefixedSeq(row.primaryKey, "link-");
      if (seq >= this.#linkSeq) {
        this.#linkSeq = seq + 1;
      }
    }
    for (
      const row of this.#runtime.scanProjectedRelation("verifiedIdentities")
    ) {
      const seq = parsePrefixedSeq(row.primaryKey, "vid-");
      if (seq >= this.#verifiedIdSeq) {
        this.#verifiedIdSeq = seq + 1;
      }
    }
  }

  /** Helper seeding Alice, Bob, and Charlie's initial `#profile` records. */
  #seedInitialProfiles(): void {
    this.createProfile({
      principalDid: ALICE_DID,
      name: "Alice Chen",
      avatar: "🧑‍🔬",
      bio: "Runtime & CFC verification · building Common Fabric",
      hasTeamEngClearance: true,
    });
    this.addExternalLink(
      ALICE_DID,
      ALICE_DID,
      "GitHub",
      "https://github.com/alicechen",
    );
    this.addVerifiedIdentity({
      actorDid: LOOM_VERIFIER_DID,
      ownerDid: ALICE_DID,
      type: "github.login",
      value: "@alicechen",
      verifiedAt: "2026-12-01T18:00:00Z",
      carryLoomIntegrity: true,
    });

    this.createProfile({
      principalDid: BOB_DID,
      name: "Bob Rivera",
      avatar: "🧑‍🍳",
      bio: "Patterns, Cozy Lunch Poll host & Topics gardener",
      hasTeamEngClearance: true,
    });
    this.addExternalLink(
      BOB_DID,
      BOB_DID,
      "Site",
      "https://bob.example",
    );
    this.addVerifiedIdentity({
      actorDid: LOOM_VERIFIER_DID,
      ownerDid: BOB_DID,
      type: "github.login",
      value: "@bobrivera",
      verifiedAt: "2026-12-02T19:00:00Z",
      carryLoomIntegrity: true,
    });

    this.createProfile({
      principalDid: CHARLIE_DID,
      name: "Charlie Kim",
      avatar: "🎨",
      bio: "Design systems & cf-* Lit components",
      hasTeamEngClearance: false,
    });
  }

  //
  // Static members
  //

  /**
   * Compiles `patterns/profile-home.tsx` and instantiates a `.wasm`-verified
   * `CompiledProfileWorkspace` backed by `PlanBundleRuntime`.
   */
  static async create(options?: {
    readonly spaceDid?: string;
    readonly dbPath?: string;
  }): Promise<CompiledProfileWorkspace> {
    const bundle = compilePatternSource({
      file: "patterns/profile-home.tsx",
      sourceText: PROFILE_HOME_PATTERN_SOURCE,
      patternName: "ProfileHome",
    });
    const runtime = await PlanBundleRuntime.create({
      bundle,
      spaceDid: options?.spaceDid ?? "did:key:space:profile-home",
      dbPath: options?.dbPath ?? ":memory:",
      strictWasmIsolation: true,
      nowMs: 1_765_100_000_000,
    });
    return new CompiledProfileWorkspace(runtime);
  }
}
