/**
 * Pure untrusted `ProfileHome`, `profileFace`, and `OwnerPrivate` `ShareInbox`
 * pattern compiled ahead of time by `compilePatternSource()` into a verified
 * `.wasm` `PlanBundle` executed by `PlanBundleRuntime`.
 */

import {
  assert,
  defineHandler,
  defineRelation,
  defineView,
  isNull,
  NAME,
  pattern,
  scan,
  strSplitAt,
  strSplitCount,
  strTrim,
  UI,
} from "../src/stdlib/pattern-dsl.ts";

/** Reviewed `<TrustedSurface>` identifier for owner profile edits. */
export const TRUSTED_PROFILE_HOME_SURFACE = "ProfileHome";

/** Reviewed `<TrustedSurface>` action identifier for owner profile edits. */
export const TRUSTED_PROFILE_EDIT_ACTION = "EditProfile";

/** Reviewed `<TrustedSurface>` identifier for `PrivateInbox` recovery. */
export const PRIVATE_INBOX_REFUSAL_SURFACE = "PrivateInboxRefusalSurface";

/** Reviewed `<TrustedSurface>` action for replacing a refused `PrivateInbox`. */
export const REPLACE_REFUSED_PRIVATE_INBOX_ACTION =
  "ReplaceRefusedPrivateInbox";

/** Integrity floor atom required on Loom-verified external identity claims. */
export const LOOM_VERIFIED_EXTERNAL_IDENTITY_INTEGRITY =
  "cfc-loom-verified-external-identity";

/** Authoritative Loom verifier principal DID allowed to mint identity claims. */
export const LOOM_VERIFIER_DID = "did:key:z6MkLoomVerifier";

/**
 * Primary and secondary user profiles carrying kernel `represents-principal`
 * row claims and per-slot `authored-by` integrity claims under
 * `OwnerProtectedProfileWrite` (`ownerColumn: "principalDid"`).
 */
export const Profiles = defineRelation("profiles", {
  relationId: 1,
  primaryKey: "profileId",
  writeAuthorizedPrincipals: ["*"],
  ownerColumn: "principalDid",
  stampAuthoredByCaller: true,
  stampRepresentsCaller: true,
  columns: {
    profileId: { kind: "utf8", fieldUid: 1 },
    principalDid: { kind: "utf8", fieldUid: 2 },
    name: { kind: "utf8", fieldUid: 3 },
    avatar: { kind: "utf8", fieldUid: 4 },
    picture: { kind: "bytes", nullable: true, fieldUid: 5 },
    bio: { kind: "utf8", fieldUid: 6 },
    hasTeamEngClearance: { kind: "bool", fieldUid: 7 },
    writerPrincipalDid: { kind: "utf8", fieldUid: 8 },
    updatedAt: { kind: "utf8", fieldUid: 9 },
  },
});

/** Owner-protected external `http(s)://` links attached to a `ProfileHome`. */
export const ExternalLinks = defineRelation("externalLinks", {
  relationId: 2,
  primaryKey: "id",
  writeAuthorizedPrincipals: ["*"],
  ownerColumn: "ownerDid",
  stampAuthoredByCaller: true,
  columns: {
    id: { kind: "utf8", fieldUid: 10 },
    ownerDid: { kind: "utf8", fieldUid: 11 },
    label: { kind: "utf8", fieldUid: 12 },
    url: { kind: "utf8", fieldUid: 13 },
  },
});

/** Loom-verified external identity claims gated by `requiredIntegFloor`. */
export const VerifiedIdentities = defineRelation("verifiedIdentities", {
  relationId: 3,
  primaryKey: "id",
  writeAuthorizedPrincipals: ["*"],
  stampAuthoredByCaller: true,
  columns: {
    id: { kind: "utf8", fieldUid: 20 },
    ownerDid: { kind: "utf8", fieldUid: 21 },
    type: { kind: "utf8", fieldUid: 22 },
    value: {
      kind: "utf8",
      fieldUid: 23,
      requiredIntegFloor: [LOOM_VERIFIED_EXTERNAL_IDENTITY_INTEGRITY],
    },
    verifiedAt: { kind: "utf8", fieldUid: 24 },
    issuerDid: { kind: "utf8", fieldUid: 25 },
  },
});

/**
 * Per-user `OwnerPrivate` `ShareInbox` routed into each recipient's isolated
 * `.uhot` partition via `recipientColumn: "toPrincipalDid"`.
 */
export const Inbox = defineRelation("inbox", {
  relationId: 4,
  primaryKey: "id",
  writeAuthorizedPrincipals: ["*"],
  confidentiality: "owner-private",
  sharedPartitionMaxExistenceConfId: 0,
  recipientColumn: "toPrincipalDid",
  columns: {
    id: { kind: "utf8", fieldUid: 30 },
    kind: { kind: "utf8", fieldUid: 31 },
    title: { kind: "utf8", fieldUid: 32 },
    resourceId: { kind: "utf8", fieldUid: 33 },
    fromPrincipalDid: { kind: "utf8", fieldUid: 34 },
    toPrincipalDid: { kind: "utf8", fieldUid: 35 },
    status: { kind: "utf8", fieldUid: 36 },
    deliveredAt: { kind: "utf8", fieldUid: 37 },
    roomId: { kind: "utf8", nullable: true, fieldUid: 38 },
  },
});

/**
 * Unverified profile fixture table (`stampRepresentsCaller: false`) used by
 * negative security tests proving consumers refuse forged profile handles.
 */
export const UnverifiedProfiles = defineRelation("unverifiedProfiles", {
  relationId: 5,
  primaryKey: "profileId",
  writeAuthorizedPrincipals: ["*"],
  stampAuthoredByCaller: true,
  stampRepresentsCaller: false,
  columns: {
    profileId: { kind: "utf8", fieldUid: 50 },
    principalDid: { kind: "utf8", fieldUid: 51 },
    name: { kind: "utf8", fieldUid: 52 },
    avatar: { kind: "utf8", fieldUid: 53 },
    picture: { kind: "bytes", nullable: true, fieldUid: 54 },
    bio: { kind: "utf8", fieldUid: 55 },
    hasTeamEngClearance: { kind: "bool", fieldUid: 56 },
    writerPrincipalDid: { kind: "utf8", fieldUid: 57 },
    updatedAt: { kind: "utf8", fieldUid: 58 },
  },
});

/** Keyed incremental view over `Profiles` supporting `profileFace` verification. */
export const profileFaces = defineView("profileFaces", scan(Profiles), {
  keyLookupColumn: "profileId",
});

/** Keyed incremental view over `ExternalLinks`. */
export const externalLinksView = defineView(
  "externalLinksView",
  scan(ExternalLinks),
  { keyLookupColumn: "id" },
);

/** Keyed incremental view over Loom `VerifiedIdentities`. */
export const verifiedIdentitiesView = defineView(
  "verifiedIdentitiesView",
  scan(VerifiedIdentities),
  { keyLookupColumn: "id" },
);

/** Per-viewer isolated `ShareInbox` view over `Inbox`. */
export const inboxView = defineView("inboxView", scan(Inbox), {
  keyLookupColumn: "id",
});

/** Creates a primary or secondary profile stamped with `represents-principal`. */
export const createProfile = defineHandler(
  "createProfile",
  {
    ownerKeyParam: "principalDid",
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "nowIso", kind: "utf8", systemBinding: "nowIso" },
      { name: "principalDid", kind: "utf8", optional: true },
      { name: "profileId", kind: "utf8", optional: true },
      { name: "name", kind: "utf8" },
      { name: "avatar", kind: "utf8" },
      { name: "picture", kind: "bytes", optional: true },
      { name: "bio", kind: "utf8", optional: true },
      { name: "hasTeamEngClearance", kind: "bool", optional: true },
    ],
    returnType: "utf8",
  },
  ({
    callerDid,
    nowIso,
    principalDid,
    profileId,
    name,
    avatar,
    picture,
    bio,
    hasTeamEngClearance,
  }) => {
    let ownerDid = callerDid;
    if (!isNull(principalDid)) {
      ownerDid = strTrim(principalDid);
    }
    assert(
      ownerDid === callerDid,
      "OwnerProtectedProfileWrite",
      "Principal cannot create a profile owned by another DID",
    );

    const cleanName = strTrim(name);
    assert(
      cleanName.length > 0,
      "EMPTY_PROFILE_NAME",
      "Profile name cannot be empty",
    );

    let resolvedProfileId = ownerDid;
    if (!isNull(profileId)) {
      resolvedProfileId = strTrim(profileId);
    }
    assert(
      resolvedProfileId.length > 0,
      "EMPTY_PROFILE_ID",
      "Profile ID cannot be empty",
    );

    const trimmedAvatar = strTrim(avatar);
    const cleanAvatar = trimmedAvatar.length > 0 ? trimmedAvatar : "🙂";

    let cleanBio = "";
    if (!isNull(bio)) {
      cleanBio = strTrim(bio);
    }

    let teamEng = false;
    if (!isNull(hasTeamEngClearance)) {
      teamEng = hasTeamEngClearance;
    }

    if (!isNull(picture)) {
      Profiles.set(resolvedProfileId, {
        profileId: resolvedProfileId,
        principalDid: ownerDid,
        name: cleanName,
        avatar: cleanAvatar,
        picture,
        bio: cleanBio,
        hasTeamEngClearance: teamEng,
        writerPrincipalDid: callerDid,
        updatedAt: nowIso,
      });
    } else {
      Profiles.set(resolvedProfileId, {
        profileId: resolvedProfileId,
        principalDid: ownerDid,
        name: cleanName,
        avatar: cleanAvatar,
        bio: cleanBio,
        hasTeamEngClearance: teamEng,
        writerPrincipalDid: callerDid,
        updatedAt: nowIso,
      });
    }
    return resolvedProfileId;
  },
);

/**
 * Updates `name`, `avatar`, `picture`, or `bio` on an owned profile under
 * `<TrustedSurface>` attestation and `OwnerProtectedProfileWrite`.
 */
export const editProfile = defineHandler(
  "editProfile",
  {
    ownerKeyParam: "ownerDid",
    trustedSurface: {
      surfaceId: TRUSTED_PROFILE_HOME_SURFACE,
      actionId: TRUSTED_PROFILE_EDIT_ACTION,
    },
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "nowIso", kind: "utf8", systemBinding: "nowIso" },
      { name: "ownerDid", kind: "utf8", optional: true },
      { name: "profileId", kind: "utf8", optional: true },
      { name: "name", kind: "utf8", optional: true },
      { name: "avatar", kind: "utf8", optional: true },
      { name: "picture", kind: "bytes", optional: true },
      { name: "clearPicture", kind: "bool", optional: true },
      { name: "bio", kind: "utf8", optional: true },
    ],
    returnType: "utf8",
  },
  ({
    callerDid,
    nowIso,
    ownerDid,
    profileId,
    name,
    avatar,
    picture,
    clearPicture,
    bio,
  }) => {
    let targetOwner = callerDid;
    if (!isNull(ownerDid)) {
      targetOwner = strTrim(ownerDid);
    }
    assert(
      targetOwner === callerDid,
      "OwnerProtectedProfileWrite",
      "Principal cannot mutate another owner's profile",
    );

    let targetProfileId = targetOwner;
    if (!isNull(profileId)) {
      targetProfileId = strTrim(profileId);
    }
    assert(
      Profiles.has(targetProfileId),
      "PROFILE_NOT_FOUND",
      "No ProfileHome exists for target profile",
    );

    const existing = Profiles.get(targetProfileId);
    assert(
      existing.principalDid === callerDid,
      "OwnerProtectedProfileWrite",
      "Existing profile belongs to another principal",
    );

    let nextName = existing.name;
    if (!isNull(name)) {
      const trimmedName = strTrim(name);
      assert(
        trimmedName.length > 0,
        "EMPTY_PROFILE_NAME",
        "Profile name cannot be empty",
      );
      nextName = trimmedName;
    }

    let nextAvatar = existing.avatar;
    if (!isNull(avatar)) {
      nextAvatar = strTrim(avatar);
    }

    let nextBio = existing.bio;
    if (!isNull(bio)) {
      nextBio = strTrim(bio);
    }

    let dropPicture = false;
    if (!isNull(clearPicture)) {
      dropPicture = clearPicture;
    }

    if (!isNull(picture)) {
      Profiles.set(targetProfileId, {
        profileId: existing.profileId,
        principalDid: existing.principalDid,
        name: nextName,
        avatar: nextAvatar,
        picture,
        bio: nextBio,
        hasTeamEngClearance: existing.hasTeamEngClearance,
        writerPrincipalDid: callerDid,
        updatedAt: nowIso,
      });
    } else if (!dropPicture && !isNull(existing.picture)) {
      Profiles.set(targetProfileId, {
        profileId: existing.profileId,
        principalDid: existing.principalDid,
        name: nextName,
        avatar: nextAvatar,
        picture: existing.picture,
        bio: nextBio,
        hasTeamEngClearance: existing.hasTeamEngClearance,
        writerPrincipalDid: callerDid,
        updatedAt: nowIso,
      });
    } else {
      Profiles.set(targetProfileId, {
        profileId: existing.profileId,
        principalDid: existing.principalDid,
        name: nextName,
        avatar: nextAvatar,
        bio: nextBio,
        hasTeamEngClearance: existing.hasTeamEngClearance,
        writerPrincipalDid: callerDid,
        updatedAt: nowIso,
      });
    }
    return targetProfileId;
  },
);

/**
 * Verifies a `<TrustedSurface>` owner edit gesture without mutating stored
 * profile fields.
 */
export const verifyOwnerEdit = defineHandler(
  "verifyOwnerEdit",
  {
    ownerKeyParam: "ownerDid",
    trustedSurface: {
      surfaceId: TRUSTED_PROFILE_HOME_SURFACE,
      actionId: TRUSTED_PROFILE_EDIT_ACTION,
    },
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "ownerDid", kind: "utf8", optional: true },
    ],
    returnType: "bool",
  },
  ({ callerDid, ownerDid }) => {
    let targetOwner = callerDid;
    if (!isNull(ownerDid)) {
      targetOwner = strTrim(ownerDid);
    }
    assert(
      targetOwner === callerDid,
      "OwnerProtectedProfileWrite",
      "Principal cannot attest edits for another owner's profile",
    );
    return true;
  },
);

/** Validates and inserts an owner-protected `http(s)://` external link. */
export const addExternalLink = defineHandler(
  "addExternalLink",
  {
    ownerKeyParam: "ownerDid",
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "ownerDid", kind: "utf8", optional: true },
      { name: "linkId", kind: "utf8" },
      { name: "label", kind: "utf8" },
      { name: "url", kind: "utf8" },
    ],
    returnType: "utf8",
  },
  ({ callerDid, ownerDid, linkId, label, url }) => {
    let targetOwner = callerDid;
    if (!isNull(ownerDid)) {
      targetOwner = strTrim(ownerDid);
    }
    assert(
      targetOwner === callerDid,
      "OwnerProtectedProfileWrite",
      "Principal cannot add external links to another owner's profile",
    );
    assert(
      Profiles.has(targetOwner),
      "PROFILE_NOT_FOUND",
      "No ProfileHome exists for owner",
    );
    const cleanUrl = strTrim(url);
    assert(
      cleanUrl.startsWith("https://") || cleanUrl.startsWith("http://"),
      "INVALID_EXTERNAL_URL",
      "External link URL must use http(s)://",
    );
    const trimmedLabel = strTrim(label);
    const cleanLabel = trimmedLabel.length > 0 ? trimmedLabel : cleanUrl;
    ExternalLinks.set(linkId, {
      id: linkId,
      ownerDid: targetOwner,
      label: cleanLabel,
      url: cleanUrl,
    });
    return linkId;
  },
);

/** Removes an owner-protected external link by `linkId`. */
export const removeExternalLink = defineHandler(
  "removeExternalLink",
  {
    ownerKeyParam: "ownerDid",
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "ownerDid", kind: "utf8", optional: true },
      { name: "linkId", kind: "utf8" },
    ],
    returnType: "bool",
  },
  ({ callerDid, ownerDid, linkId }) => {
    let targetOwner = callerDid;
    if (!isNull(ownerDid)) {
      targetOwner = strTrim(ownerDid);
    }
    assert(
      targetOwner === callerDid,
      "OwnerProtectedProfileWrite",
      "Principal cannot remove external links from another owner's profile",
    );
    if (!ExternalLinks.has(linkId)) {
      return false;
    }
    const existing = ExternalLinks.get(linkId);
    if (existing.ownerDid !== targetOwner) {
      return false;
    }
    ExternalLinks.delete(linkId);
    return true;
  },
);

/**
 * Attaches a Loom-verified external identity claim after enforcing
 * `requiredIntegFloor: ["cfc-loom-verified-external-identity"]`.
 */
export const attachVerifiedIdentity = defineHandler(
  "attachVerifiedIdentity",
  {
    requiredIntegFloor: [LOOM_VERIFIED_EXTERNAL_IDENTITY_INTEGRITY],
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "nowIso", kind: "utf8", systemBinding: "nowIso" },
      { name: "identityId", kind: "utf8" },
      { name: "ownerDid", kind: "utf8" },
      { name: "claimType", kind: "utf8" },
      { name: "claimValue", kind: "utf8" },
      { name: "verifiedAt", kind: "utf8", optional: true },
    ],
    returnType: "utf8",
  },
  ({
    callerDid,
    nowIso,
    identityId,
    ownerDid,
    claimType,
    claimValue,
    verifiedAt,
  }) => {
    assert(
      callerDid === LOOM_VERIFIER_DID,
      "CFC_INTEGRITY_FLOOR_UNMET",
      "VerifiedExternalIdentity requires Loom verifier issuer",
    );
    assert(
      Profiles.has(ownerDid),
      "PROFILE_NOT_FOUND",
      "No ProfileHome exists for ownerDid",
    );
    const cleanType = strTrim(claimType);
    const cleanValue = strTrim(claimValue);
    assert(
      cleanType.length > 0 && cleanValue.length > 0,
      "INVALID_VERIFIED_IDENTITY",
      "VerifiedExternalIdentity requires type and value",
    );
    let stampIso = nowIso;
    if (!isNull(verifiedAt)) {
      stampIso = strTrim(verifiedAt);
    }
    VerifiedIdentities.set(identityId, {
      id: identityId,
      ownerDid,
      type: cleanType,
      value: cleanValue,
      verifiedAt: stampIso,
      issuerDid: callerDid,
    });
    return identityId;
  },
);

/**
 * Delivers an anti-spoofed share offer into `toPrincipalDid`'s `OwnerPrivate`
 * `.uhot` user partition.
 */
export const sendInboxOffer = defineHandler(
  "sendInboxOffer",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "nowIso", kind: "utf8", systemBinding: "nowIso" },
      { name: "offerId", kind: "utf8" },
      { name: "fromPrincipalDid", kind: "utf8" },
      { name: "toPrincipalDid", kind: "utf8" },
      { name: "kind", kind: "utf8" },
      { name: "title", kind: "utf8" },
      { name: "resourceId", kind: "utf8" },
      { name: "roomId", kind: "utf8", optional: true },
    ],
    returnType: "utf8",
  },
  ({
    callerDid,
    nowIso,
    offerId,
    fromPrincipalDid,
    toPrincipalDid,
    kind,
    title,
    resourceId,
    roomId,
  }) => {
    assert(
      callerDid === fromPrincipalDid,
      "INBOX_ANTI_SPOOFING",
      "ShareInbox anti-spoofing: callerDid must equal fromPrincipalDid",
    );
    if (!isNull(roomId)) {
      Inbox.set(offerId, {
        id: offerId,
        kind,
        title,
        resourceId,
        fromPrincipalDid: callerDid,
        toPrincipalDid,
        status: "pending",
        deliveredAt: nowIso,
        roomId,
      });
    } else {
      Inbox.set(offerId, {
        id: offerId,
        kind,
        title,
        resourceId,
        fromPrincipalDid: callerDid,
        toPrincipalDid,
        status: "pending",
        deliveredAt: nowIso,
      });
    }
    return offerId;
  },
);

/** Marks a pending offer in the caller's `OwnerPrivate` inbox as accepted. */
export const acceptInboxOffer = defineHandler(
  "acceptInboxOffer",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "offerId", kind: "utf8" },
    ],
    returnType: "utf8",
  },
  ({ callerDid, offerId }) => {
    assert(
      Inbox.has(offerId),
      "OFFER_NOT_FOUND",
      "Inbox offer not found for viewer",
    );
    const cur = Inbox.get(offerId);
    assert(
      cur.toPrincipalDid === callerDid,
      "CFC_BOUNDARY_REFUSED",
      "PrivateInbox offer belongs to another recipient",
    );
    if (!isNull(cur.roomId)) {
      Inbox.set(offerId, {
        id: cur.id,
        kind: cur.kind,
        title: cur.title,
        resourceId: cur.resourceId,
        fromPrincipalDid: cur.fromPrincipalDid,
        toPrincipalDid: cur.toPrincipalDid,
        status: "accepted",
        deliveredAt: cur.deliveredAt,
        roomId: cur.roomId,
      });
    } else {
      Inbox.set(offerId, {
        id: cur.id,
        kind: cur.kind,
        title: cur.title,
        resourceId: cur.resourceId,
        fromPrincipalDid: cur.fromPrincipalDid,
        toPrincipalDid: cur.toPrincipalDid,
        status: "accepted",
        deliveredAt: cur.deliveredAt,
      });
    }
    return offerId;
  },
);

/** Marks a pending offer in the caller's `OwnerPrivate` inbox as dismissed. */
export const dismissInboxOffer = defineHandler(
  "dismissInboxOffer",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "offerId", kind: "utf8" },
    ],
    returnType: "utf8",
  },
  ({ callerDid, offerId }) => {
    assert(
      Inbox.has(offerId),
      "OFFER_NOT_FOUND",
      "Inbox offer not found for viewer",
    );
    const cur = Inbox.get(offerId);
    assert(
      cur.toPrincipalDid === callerDid,
      "CFC_BOUNDARY_REFUSED",
      "PrivateInbox offer belongs to another recipient",
    );
    if (!isNull(cur.roomId)) {
      Inbox.set(offerId, {
        id: cur.id,
        kind: cur.kind,
        title: cur.title,
        resourceId: cur.resourceId,
        fromPrincipalDid: cur.fromPrincipalDid,
        toPrincipalDid: cur.toPrincipalDid,
        status: "dismissed",
        deliveredAt: cur.deliveredAt,
        roomId: cur.roomId,
      });
    } else {
      Inbox.set(offerId, {
        id: cur.id,
        kind: cur.kind,
        title: cur.title,
        resourceId: cur.resourceId,
        fromPrincipalDid: cur.fromPrincipalDid,
        toPrincipalDid: cur.toPrincipalDid,
        status: "dismissed",
        deliveredAt: cur.deliveredAt,
      });
    }
    return offerId;
  },
);

/**
 * Replaces a refused `PrivateInbox` for the caller when attested by the
 * reviewed `PrivateInboxRefusalSurface` `<TrustedSurface>`.
 */
export const replaceRefusedPrivateInbox = defineHandler(
  "replaceRefusedPrivateInbox",
  {
    trustedSurface: {
      surfaceId: PRIVATE_INBOX_REFUSAL_SURFACE,
      actionId: REPLACE_REFUSED_PRIVATE_INBOX_ACTION,
    },
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "offerIdsNl", kind: "utf8", optional: true },
    ],
    returnType: "i64",
  },
  ({ offerIdsNl }) => {
    let removed = 0;
    if (!isNull(offerIdsNl)) {
      const count = strSplitCount(offerIdsNl, "\n");
      for (let i = 0; i < count; i++) {
        const id = strSplitAt(offerIdsNl, "\n", i);
        if (id.length > 0) {
          Inbox.delete(id);
          removed = removed + 1;
        }
      }
    }
    return removed;
  },
);

/**
 * Stages an unverified profile fixture (`stampRepresentsCaller: false`) so
 * negative tests can prove downstream patterns reject forged profile records.
 */
export const stageUnverifiedProfileForTesting = defineHandler(
  "stageUnverifiedProfileForTesting",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "nowIso", kind: "utf8", systemBinding: "nowIso" },
      { name: "profileId", kind: "utf8" },
      { name: "claimedPrincipalDid", kind: "utf8" },
      { name: "name", kind: "utf8" },
      { name: "avatar", kind: "utf8" },
    ],
    returnType: "utf8",
  },
  ({ callerDid, nowIso, profileId, claimedPrincipalDid, name, avatar }) => {
    const cleanName = strTrim(name);
    const cleanAvatar = strTrim(avatar);
    UnverifiedProfiles.set(profileId, {
      profileId,
      principalDid: claimedPrincipalDid,
      name: cleanName.length > 0 ? cleanName : "Forged",
      avatar: cleanAvatar.length > 0 ? cleanAvatar : "🕵️",
      bio: "",
      hasTeamEngClearance: false,
      writerPrincipalDid: callerDid,
      updatedAt: nowIso,
    });
    return profileId;
  },
);

/** Default `ProfileHome` pattern module exporting reviewed UI surfaces. */
export default pattern(() => {
  return {
    [NAME]: "ProfileHome",
    [UI]: (
      <cf-theme>
        <cf-screen
          data-ui-pattern={TRUSTED_PROFILE_HOME_SURFACE}
          data-ui-action={TRUSTED_PROFILE_EDIT_ACTION}
        >
          <cf-card>
            <cf-avatar name="Profile" />
            <cf-input placeholder="Display name" />
            <cf-input placeholder="Avatar emoji" />
            <cf-textarea placeholder="Bio" />
            <cf-button data-ui-action={TRUSTED_PROFILE_EDIT_ACTION}>
              Save Profile
            </cf-button>
          </cf-card>
          <cf-card
            data-ui-pattern={PRIVATE_INBOX_REFUSAL_SURFACE}
            data-ui-action={REPLACE_REFUSED_PRIVATE_INBOX_ACTION}
          >
            <cf-button data-ui-action={REPLACE_REFUSED_PRIVATE_INBOX_ACTION}>
              Replace Refused Private Inbox
            </cf-button>
          </cf-card>
        </cf-screen>
      </cf-theme>
    ),
    profileFaces,
    externalLinksView,
    verifiedIdentitiesView,
    inboxView,
  };
});
