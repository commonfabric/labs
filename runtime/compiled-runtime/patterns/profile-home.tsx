/**
 * Self-contained `ProfileHome`, `#profile` face directory, and `OwnerPrivate`
 * `ShareInbox` pattern compiled ahead of time by `compilePatternSource()` into
 * a verified `.wasm` `PlanBundle` executed by `PlanBundleRuntime` and
 * `SpaceHost`.
 */

import {
  assert,
  bindUiState,
  capHandleId,
  type CompiledViewRef,
  defineConfClass,
  defineHandler,
  defineRelation,
  defineView,
  isNull,
  mintCap,
  NAME,
  pattern,
  scan,
  setUiState,
  strSplitAt,
  strSplitCount,
  strTrim,
  UI,
  uiState,
  viewCount,
} from "../src/stdlib/pattern-dsl.ts";

/** Extracts the projected row record type of a `CompiledViewRef<R>`. */
type ViewRow<V> = V extends CompiledViewRef<infer R> ? R : never;

/** Bundle-local confidentiality class ID for `OwnerPrivate` inbox rows. */
export const OWNER_PRIVATE_CONF = defineConfClass(2, ["owner-private"]);

/** Reviewed `<TrustedSurface>` identifier for owner profile mutations. */
export const PROFILE_HOME_OWNER_SURFACE = "ProfileHomeOwnerSurface";

/** Reviewed `<TrustedSurface>` action identifier for saving profile edits. */
export const PROFILE_EDIT_SAVE_ACTION = "ProfileEditSave";

/** Reviewed `<TrustedSurface>` identifier for `PrivateInbox` recovery. */
export const PRIVATE_INBOX_REFUSAL_SURFACE = "PrivateInboxRefusalSurface";

/** Reviewed `<TrustedSurface>` action for replacing a refused `PrivateInbox`. */
export const REPLACE_REFUSED_PRIVATE_INBOX_ACTION =
  "ReplaceRefusedPrivateInbox";

/** Integrity floor atom required on Loom-verified external identity claims. */
export const LOOM_VERIFIED_EXTERNAL_IDENTITY_INTEGRITY =
  "loom-verified-external-identity";

/**
 * Primary user profiles keyed by `principalDid`, stamping kernel
 * `represents-principal` and `authored-by` integrity claims under
 * `ownerColumn: "principalDid"`.
 */
export const Profiles = defineRelation("profiles", {
  relationId: 1,
  primaryKey: "principalDid",
  skipPolicy: "audited",
  writeAuthorizedPrincipals: ["*"],
  ownerColumn: "principalDid",
  stampRepresentsCaller: true,
  stampAuthoredByCaller: true,
  columns: {
    profileId: "utf8",
    principalDid: "utf8",
    name: "utf8",
    avatar: "utf8",
    picture: { kind: "bytes", nullable: true },
    bio: "utf8",
    writerPrincipalDid: "utf8",
    updatedAt: "utf8",
  },
});

/** Owner-protected external `http(s)://` links attached to a `ProfileHome`. */
export const ExternalLinks = defineRelation("externalLinks", {
  relationId: 2,
  primaryKey: "id",
  skipPolicy: "audited",
  writeAuthorizedPrincipals: ["*"],
  ownerColumn: "ownerDid",
  stampAuthoredByCaller: true,
  columns: {
    id: "utf8",
    ownerDid: "utf8",
    label: "utf8",
    url: "utf8",
    addedAt: "utf8",
  },
});

/** Loom-verified external identity claims gated by `requiredIntegFloor`. */
export const VerifiedIdentities = defineRelation("verifiedIdentities", {
  relationId: 3,
  primaryKey: "id",
  skipPolicy: "audited",
  writeAuthorizedPrincipals: ["*"],
  stampAuthoredByCaller: true,
  columns: {
    id: "utf8",
    ownerDid: "utf8",
    claimType: {
      kind: "utf8",
      requiredIntegFloor: [LOOM_VERIFIED_EXTERNAL_IDENTITY_INTEGRITY],
    },
    claimValue: {
      kind: "utf8",
      requiredIntegFloor: [LOOM_VERIFIED_EXTERNAL_IDENTITY_INTEGRITY],
    },
    verifiedAt: "utf8",
    issuerDid: "utf8",
  },
});

/**
 * Per-recipient `OwnerPrivate` `ShareInbox` routed into each recipient's
 * isolated `.uhot` partition via `recipientColumn: "toPrincipalDid"`.
 */
export const Inbox = defineRelation("inbox", {
  relationId: 4,
  primaryKey: "id",
  skipPolicy: "audited",
  writeAuthorizedPrincipals: ["*"],
  recipientColumn: "toPrincipalDid",
  declaredConfId: OWNER_PRIVATE_CONF,
  sharedPartitionMaxExistenceConfId: OWNER_PRIVATE_CONF,
  columns: {
    id: "utf8",
    kind: "utf8",
    title: "utf8",
    resourceId: "utf8",
    fromPrincipalDid: "utf8",
    toPrincipalDid: "utf8",
    status: "utf8",
    deliveredAt: "utf8",
    roomId: { kind: "utf8", nullable: true },
  },
});

/**
 * Unverified profile fixture table (`stampRepresentsCaller: false`) used by
 * negative security tests proving downstream spaces reject forged profiles.
 */
export const UnverifiedProfiles = defineRelation("unverifiedProfiles", {
  relationId: 5,
  primaryKey: "profileId",
  writeAuthorizedPrincipals: ["*"],
  stampAuthoredByCaller: true,
  stampRepresentsCaller: false,
  columns: {
    profileId: "utf8",
    principalDid: "utf8",
    name: "utf8",
    avatar: "utf8",
    picture: { kind: "bytes", nullable: true },
    bio: "utf8",
    writerPrincipalDid: "utf8",
    updatedAt: "utf8",
  },
});

/**
 * Cross-pattern `#profile` view imported via `defineWishRelation` across
 * `LunchPoll`, `Topics`, and `FabriChat`.
 */
export const profileFaces = defineView(
  "profileFaces",
  scan(Profiles).map((row) => ({
    profileId: row.profileId,
    principalDid: row.principalDid,
    name: row.name,
    avatar: row.avatar,
    bio: row.bio,
  })),
  { keyLookupColumn: "principalDid" },
);

/** Public `#profile` directory ordered by most recently updated first. */
export const allProfilesView = defineView(
  "allProfilesView",
  scan(Profiles).topK("updatedAt", "desc", 50),
);

/** Active viewer's own `#profile` record (`0` or `1` row). */
export const currentViewerProfile = defineView(
  "currentViewerProfile",
  {
    params: [
      { name: "viewerDid", kind: "utf8", systemBinding: "viewerDid" },
    ],
  },
  ({ viewerDid }) =>
    scan(Profiles)
      .filter((row) => row.principalDid === viewerDid)
      .topK("updatedAt", "desc", 1),
);

/** Active viewer's external `http(s)://` links ordered by creation time. */
export const viewerExternalLinks = defineView(
  "viewerExternalLinks",
  {
    params: [
      { name: "viewerDid", kind: "utf8", systemBinding: "viewerDid" },
    ],
  },
  ({ viewerDid }) =>
    scan(ExternalLinks)
      .filter((row) => row.ownerDid === viewerDid)
      .topK("addedAt", "asc", 50),
);

/** Active viewer's Loom-verified external identity claims. */
export const viewerVerifiedIdentities = defineView(
  "viewerVerifiedIdentities",
  {
    params: [
      { name: "viewerDid", kind: "utf8", systemBinding: "viewerDid" },
    ],
  },
  ({ viewerDid }) =>
    scan(VerifiedIdentities)
      .filter((row) => row.ownerDid === viewerDid)
      .topK("verifiedAt", "desc", 20),
);

/** Active viewer's isolated `OwnerPrivate` `ShareInbox` offers. */
export const inboxView = defineView(
  "inboxView",
  scan(Inbox).topK("deliveredAt", "desc", 50),
  { keyLookupColumn: "id" },
);

/** Creates the caller's `#profile` record stamped with `represents-principal`. */
export const createProfile = defineHandler(
  "createProfile",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "nowIso", kind: "utf8", systemBinding: "nowIso" },
      { name: "name", kind: "utf8" },
      { name: "avatar", kind: "utf8", optional: true },
      { name: "bio", kind: "utf8", optional: true },
      { name: "picture", kind: "bytes", optional: true },
    ],
    returnType: "utf8",
  },
  ({ callerDid, nowIso, name, avatar, bio, picture }) => {
    const cleanName = strTrim(name);
    assert(
      cleanName.length > 0,
      "EMPTY_PROFILE_NAME",
      "Profile name cannot be empty",
    );

    let cleanAvatar = "";
    if (!isNull(avatar)) {
      cleanAvatar = strTrim(avatar);
    }

    let cleanBio = "";
    if (!isNull(bio)) {
      cleanBio = strTrim(bio);
    }

    if (!isNull(picture)) {
      Profiles.set(callerDid, {
        profileId: callerDid,
        principalDid: callerDid,
        name: cleanName,
        avatar: cleanAvatar,
        picture,
        bio: cleanBio,
        writerPrincipalDid: callerDid,
        updatedAt: nowIso,
      });
    } else {
      Profiles.set(callerDid, {
        profileId: callerDid,
        principalDid: callerDid,
        name: cleanName,
        avatar: cleanAvatar,
        bio: cleanBio,
        writerPrincipalDid: callerDid,
        updatedAt: nowIso,
      });
    }
    return callerDid;
  },
);

/**
 * Updates non-null fields on the caller's `#profile` under `<TrustedSurface>`
 * attestation (`ProfileHomeOwnerSurface` / `ProfileEditSave`) and
 * `ownerKeyParam: "ownerDid"`.
 */
export const editProfile = defineHandler(
  "editProfile",
  {
    trustedSurface: {
      surfaceId: PROFILE_HOME_OWNER_SURFACE,
      actionId: PROFILE_EDIT_SAVE_ACTION,
    },
    ownerKeyParam: "ownerDid",
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "nowIso", kind: "utf8", systemBinding: "nowIso" },
      { name: "ownerDid", kind: "utf8", optional: true },
      { name: "name", kind: "utf8", optional: true },
      { name: "avatar", kind: "utf8", optional: true },
      { name: "bio", kind: "utf8", optional: true },
      { name: "picture", kind: "bytes", optional: true },
      { name: "clearAvatar", kind: "bool", optional: true },
      { name: "clearPicture", kind: "bool", optional: true },
    ],
    returnType: "utf8",
  },
  ({
    callerDid,
    nowIso,
    ownerDid,
    name,
    avatar,
    bio,
    picture,
    clearAvatar,
    clearPicture,
  }) => {
    let targetDid = callerDid;
    if (!isNull(ownerDid)) {
      const trimmedOwner = strTrim(ownerDid);
      if (trimmedOwner.length > 0) {
        targetDid = trimmedOwner;
      }
    }
    assert(
      targetDid === callerDid,
      "OwnerProtectedProfileWrite",
      "Principal cannot mutate another owner's profile",
    );
    assert(
      Profiles.has(targetDid),
      "PROFILE_NOT_FOUND",
      "No ProfileHome exists for target principal",
    );

    const existing = Profiles.get(targetDid);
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
    if (!isNull(clearAvatar) && clearAvatar) {
      nextAvatar = "";
    } else if (!isNull(avatar)) {
      nextAvatar = strTrim(avatar);
    }

    let nextBio = existing.bio;
    if (!isNull(bio)) {
      nextBio = strTrim(bio);
    }

    const shouldClearPicture = !isNull(clearPicture) && clearPicture;
    if (!shouldClearPicture && !isNull(picture)) {
      Profiles.set(targetDid, {
        profileId: existing.profileId,
        principalDid: existing.principalDid,
        name: nextName,
        avatar: nextAvatar,
        picture,
        bio: nextBio,
        writerPrincipalDid: callerDid,
        updatedAt: nowIso,
      });
    } else if (!shouldClearPicture && !isNull(existing.picture)) {
      Profiles.set(targetDid, {
        profileId: existing.profileId,
        principalDid: existing.principalDid,
        name: nextName,
        avatar: nextAvatar,
        picture: existing.picture,
        bio: nextBio,
        writerPrincipalDid: callerDid,
        updatedAt: nowIso,
      });
    } else {
      Profiles.set(targetDid, {
        profileId: existing.profileId,
        principalDid: existing.principalDid,
        name: nextName,
        avatar: nextAvatar,
        bio: nextBio,
        writerPrincipalDid: callerDid,
        updatedAt: nowIso,
      });
    }
    return targetDid;
  },
);

/**
 * Verifies a `<TrustedSurface>` owner edit gesture without mutating stored
 * profile fields.
 */
export const verifyOwnerEdit = defineHandler(
  "verifyOwnerEdit",
  {
    trustedSurface: {
      surfaceId: PROFILE_HOME_OWNER_SURFACE,
      actionId: PROFILE_EDIT_SAVE_ACTION,
    },
    ownerKeyParam: "ownerDid",
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "ownerDid", kind: "utf8", optional: true },
    ],
    returnType: "bool",
  },
  ({ callerDid, ownerDid }) => {
    let targetDid = callerDid;
    if (!isNull(ownerDid)) {
      const trimmedOwner = strTrim(ownerDid);
      if (trimmedOwner.length > 0) {
        targetDid = trimmedOwner;
      }
    }
    assert(
      targetDid === callerDid,
      "OwnerProtectedProfileWrite",
      "Principal cannot attest edits for another owner's profile",
    );
    return true;
  },
);

/**
 * Mints a link ID inside `.wasm` when `linkId` is omitted and attaches an
 * owner-protected `http(s)://` link to the caller's `#profile`.
 */
export const addExternalLink = defineHandler(
  "addExternalLink",
  {
    ownerKeyParam: "ownerDid",
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "spaceDid", kind: "utf8", systemBinding: "spaceDid" },
      { name: "nowIso", kind: "utf8", systemBinding: "nowIso" },
      { name: "ownerDid", kind: "utf8", optional: true },
      { name: "linkId", kind: "utf8", optional: true },
      { name: "label", kind: "utf8" },
      { name: "url", kind: "utf8" },
    ],
    returnType: "utf8",
  },
  ({ callerDid, spaceDid, nowIso, ownerDid, linkId, label, url }) => {
    let targetOwner = callerDid;
    if (!isNull(ownerDid)) {
      const trimmedOwner = strTrim(ownerDid);
      if (trimmedOwner.length > 0) {
        targetOwner = trimmedOwner;
      }
    }
    assert(
      targetOwner === callerDid,
      "OwnerProtectedProfileWrite",
      "Principal cannot add external links to another owner's profile",
    );
    assert(
      Profiles.has(targetOwner),
      "PROFILE_NOT_FOUND",
      "Create a ProfileHome before adding external links",
    );

    const cleanUrl = strTrim(url);
    assert(
      cleanUrl.startsWith("https://") || cleanUrl.startsWith("http://"),
      "INVALID_EXTERNAL_URL",
      "External link URL must start with https:// or http://",
    );

    const trimmedLabel = strTrim(label);
    const cleanLabel = trimmedLabel.length > 0 ? trimmedLabel : cleanUrl;

    let id = "";
    if (!isNull(linkId)) {
      id = strTrim(linkId);
    }
    if (id.length === 0) {
      id = capHandleId(mintCap(spaceDid, "profile-link", "read"));
    }
    assert(
      !ExternalLinks.has(id),
      "DUPLICATE_LINK_ID",
      "External link ID already exists",
    );

    ExternalLinks.set(id, {
      id,
      ownerDid: targetOwner,
      label: cleanLabel,
      url: cleanUrl,
      addedAt: nowIso,
    });
    return id;
  },
);

/** Removes an owner-protected external link after verifying `ownerDid === callerDid`. */
export const removeExternalLink = defineHandler(
  "removeExternalLink",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "linkId", kind: "utf8" },
    ],
    returnType: "bool",
  },
  ({ callerDid, linkId }) => {
    const cleanId = strTrim(linkId);
    assert(
      ExternalLinks.has(cleanId),
      "LINK_NOT_FOUND",
      "External link not found",
    );
    const existing = ExternalLinks.get(cleanId);
    assert(
      existing.ownerDid === callerDid,
      "OwnerProtectedProfileWrite",
      "Principal cannot remove another owner's external link",
    );
    ExternalLinks.delete(cleanId);
    return true;
  },
);

/**
 * Mints and attaches a Loom-verified external identity claim gated by
 * `requiredIntegFloor: ["loom-verified-external-identity"]`.
 */
export const addVerifiedIdentity = defineHandler(
  "addVerifiedIdentity",
  {
    requiredIntegFloor: [LOOM_VERIFIED_EXTERNAL_IDENTITY_INTEGRITY],
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "spaceDid", kind: "utf8", systemBinding: "spaceDid" },
      { name: "nowIso", kind: "utf8", systemBinding: "nowIso" },
      { name: "ownerDid", kind: "utf8" },
      { name: "claimType", kind: "utf8" },
      { name: "claimValue", kind: "utf8" },
      { name: "verifiedAt", kind: "utf8", optional: true },
    ],
    returnType: "utf8",
  },
  ({
    callerDid,
    spaceDid,
    nowIso,
    ownerDid,
    claimType,
    claimValue,
    verifiedAt,
  }) => {
    const cleanOwner = strTrim(ownerDid);
    const cleanType = strTrim(claimType);
    const cleanValue = strTrim(claimValue);
    assert(
      cleanOwner.length > 0 && cleanType.length > 0 && cleanValue.length > 0,
      "INVALID_VERIFIED_IDENTITY",
      "Verified identity requires ownerDid, claimType, and claimValue",
    );
    assert(
      Profiles.has(cleanOwner),
      "PROFILE_NOT_FOUND",
      "No ProfileHome exists for ownerDid",
    );

    let stampIso = nowIso;
    if (!isNull(verifiedAt)) {
      const trimmedIso = strTrim(verifiedAt);
      if (trimmedIso.length > 0) {
        stampIso = trimmedIso;
      }
    }

    const id = capHandleId(mintCap(spaceDid, "verified-identity", "read"));
    VerifiedIdentities.set(id, {
      id,
      ownerDid: cleanOwner,
      claimType: cleanType,
      claimValue: cleanValue,
      verifiedAt: stampIso,
      issuerDid: callerDid,
    });
    return id;
  },
);

/**
 * Delivers an anti-spoofed share offer (`fromPrincipalDid: callerDid`) into
 * `toPrincipalDid`'s `OwnerPrivate` `.uhot` partition.
 */
export const sendInboxOffer = defineHandler(
  "sendInboxOffer",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "spaceDid", kind: "utf8", systemBinding: "spaceDid" },
      { name: "nowIso", kind: "utf8", systemBinding: "nowIso" },
      { name: "offerId", kind: "utf8", optional: true },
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
    spaceDid,
    nowIso,
    offerId,
    toPrincipalDid,
    kind,
    title,
    resourceId,
    roomId,
  }) => {
    const cleanRecipient = strTrim(toPrincipalDid);
    const cleanKind = strTrim(kind);
    const cleanTitle = strTrim(title);
    const cleanResource = strTrim(resourceId);
    assert(
      cleanRecipient.length > 0 &&
        cleanKind.length > 0 &&
        cleanTitle.length > 0 &&
        cleanResource.length > 0,
      "INVALID_INBOX_OFFER",
      "Inbox offer requires toPrincipalDid, kind, title, and resourceId",
    );

    let id = "";
    if (!isNull(offerId)) {
      id = strTrim(offerId);
    }
    if (id.length === 0) {
      id = capHandleId(mintCap(spaceDid, "inbox-offer", "read"));
    }
    if (Inbox.has(id)) {
      assert(
        Inbox.authorOf(id) === callerDid,
        "CFC_AUTHORSHIP_VIOLATION",
        "Cannot overwrite an inbox offer authored by another principal",
      );
    }

    if (!isNull(roomId)) {
      const cleanRoom = strTrim(roomId);
      if (cleanRoom.length > 0) {
        Inbox.set(
          id,
          {
            id,
            kind: cleanKind,
            title: cleanTitle,
            resourceId: cleanResource,
            fromPrincipalDid: callerDid,
            toPrincipalDid: cleanRecipient,
            status: "pending",
            deliveredAt: nowIso,
            roomId: cleanRoom,
          },
          OWNER_PRIVATE_CONF,
        );
      } else {
        Inbox.set(
          id,
          {
            id,
            kind: cleanKind,
            title: cleanTitle,
            resourceId: cleanResource,
            fromPrincipalDid: callerDid,
            toPrincipalDid: cleanRecipient,
            status: "pending",
            deliveredAt: nowIso,
          },
          OWNER_PRIVATE_CONF,
        );
      }
    } else {
      Inbox.set(
        id,
        {
          id,
          kind: cleanKind,
          title: cleanTitle,
          resourceId: cleanResource,
          fromPrincipalDid: callerDid,
          toPrincipalDid: cleanRecipient,
          status: "pending",
          deliveredAt: nowIso,
        },
        OWNER_PRIVATE_CONF,
      );
    }
    return id;
  },
);

/**
 * Helper for `acceptInboxOffer()` and `dismissInboxOffer()`, which verifies
 * recipient ownership and transitions `offerId` to `nextStatus`.
 */
function updateInboxOfferStatus(
  callerDid: string,
  offerId: string,
  nextStatus: string,
): string {
  const cleanId = strTrim(offerId);
  assert(
    Inbox.has(cleanId),
    "OFFER_NOT_FOUND",
    "Inbox offer not found for viewer",
  );
  const cur = Inbox.get(cleanId);
  assert(
    cur.toPrincipalDid === callerDid,
    "CFC_BOUNDARY_REFUSED",
    "PrivateInbox offer belongs to another recipient",
  );
  if (!isNull(cur.roomId)) {
    Inbox.set(
      cleanId,
      {
        id: cur.id,
        kind: cur.kind,
        title: cur.title,
        resourceId: cur.resourceId,
        fromPrincipalDid: cur.fromPrincipalDid,
        toPrincipalDid: cur.toPrincipalDid,
        status: nextStatus,
        deliveredAt: cur.deliveredAt,
        roomId: cur.roomId,
      },
      OWNER_PRIVATE_CONF,
    );
  } else {
    Inbox.set(
      cleanId,
      {
        id: cur.id,
        kind: cur.kind,
        title: cur.title,
        resourceId: cur.resourceId,
        fromPrincipalDid: cur.fromPrincipalDid,
        toPrincipalDid: cur.toPrincipalDid,
        status: nextStatus,
        deliveredAt: cur.deliveredAt,
      },
      OWNER_PRIVATE_CONF,
    );
  }
  return cleanId;
}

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
    return updateInboxOfferStatus(callerDid, offerId, "accepted");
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
    return updateInboxOfferStatus(callerDid, offerId, "dismissed");
  },
);

/**
 * Scans and clears all `OwnerPrivate` inbox rows for `callerDid` across bounded
 * 250-key passes inside `.wasm` when attested by `PrivateInboxRefusalSurface`.
 */
export const replaceRefusedPrivateInbox = defineHandler(
  "replaceRefusedPrivateInbox",
  {
    trustedSurface: {
      surfaceId: PRIVATE_INBOX_REFUSAL_SURFACE,
      actionId: REPLACE_REFUSED_PRIVATE_INBOX_ACTION,
    },
    maxFuel: 50_000,
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
    ],
    returnType: "i64",
  },
  () => {
    let removed = 0;
    for (let pass = 0; pass < 16; pass++) {
      let keysNl = "";
      if (pass === 0) {
        keysNl = Inbox.keys("", 250);
      } else if (pass === 1) {
        keysNl = Inbox.keys("", 500);
      } else if (pass === 2) {
        keysNl = Inbox.keys("", 750);
      } else if (pass === 3) {
        keysNl = Inbox.keys("", 1000);
      } else if (pass === 4) {
        keysNl = Inbox.keys("", 1250);
      } else if (pass === 5) {
        keysNl = Inbox.keys("", 1500);
      } else if (pass === 6) {
        keysNl = Inbox.keys("", 1750);
      } else if (pass === 7) {
        keysNl = Inbox.keys("", 2000);
      } else if (pass === 8) {
        keysNl = Inbox.keys("", 2250);
      } else if (pass === 9) {
        keysNl = Inbox.keys("", 2500);
      } else if (pass === 10) {
        keysNl = Inbox.keys("", 2750);
      } else if (pass === 11) {
        keysNl = Inbox.keys("", 3000);
      } else if (pass === 12) {
        keysNl = Inbox.keys("", 3250);
      } else if (pass === 13) {
        keysNl = Inbox.keys("", 3500);
      } else if (pass === 14) {
        keysNl = Inbox.keys("", 3750);
      } else {
        keysNl = Inbox.keys("", 4000);
      }
      if (keysNl.length === 0) {
        break;
      }
      const count = strSplitCount(keysNl, "\n");
      const endIdx = count < 250 ? count : 250;
      const fullEnd = endIdx - (endIdx % 4);
      for (let i = 0; i < fullEnd; i = i + 4) {
        Inbox.delete(strSplitAt(keysNl, "\n", i), OWNER_PRIVATE_CONF);
        Inbox.delete(strSplitAt(keysNl, "\n", i + 1), OWNER_PRIVATE_CONF);
        Inbox.delete(strSplitAt(keysNl, "\n", i + 2), OWNER_PRIVATE_CONF);
        Inbox.delete(strSplitAt(keysNl, "\n", i + 3), OWNER_PRIVATE_CONF);
      }
      for (let r = fullEnd; r < endIdx; r++) {
        Inbox.delete(strSplitAt(keysNl, "\n", r), OWNER_PRIVATE_CONF);
      }
      removed = removed + endIdx;
      if (count < 250) {
        break;
      }
    }
    return removed;
  },
);

/**
 * Stages an unverified profile fixture (`stampRepresentsCaller: false`) for
 * negative security testing against profile spoofing.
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
      writerPrincipalDid: callerDid,
      updatedAt: nowIso,
    });
    return profileId;
  },
);

/** Default `ProfileHome` pattern module exporting views and declarative UI. */
export default pattern(() => {
  return {
    [NAME]: "ProfileHome",
    [UI]: (
      <cf-theme>
        <cf-screen data-ui-pattern={PROFILE_HOME_OWNER_SURFACE}>
          <cf-vstack gap="3">
            {viewCount(currentViewerProfile) === 0
              ? (
                <cf-card>
                  <cf-vstack gap="3">
                    <h2>Create your #profile</h2>
                    <p className="cf-muted">
                      Set up your verified identity face to join Lunch Poll,
                      FabriChat rooms, and Topics discussions.
                    </p>
                    <cf-hstack gap="2" align="center">
                      <cf-input
                        placeholder="Avatar (e.g. 🙂)"
                        value={uiState("profileDraftAvatar", "🙂")}
                        oncf-input={bindUiState("profileDraftAvatar")}
                      />
                      <cf-input
                        placeholder="Display name"
                        value={uiState("profileDraftName")}
                        oncf-input={bindUiState("profileDraftName")}
                      />
                    </cf-hstack>
                    <cf-textarea
                      rows={3}
                      placeholder="Short bio"
                      value={uiState("profileDraftBio")}
                      oncf-input={bindUiState("profileDraftBio")}
                    />
                    <cf-hstack gap="2" align="center">
                      <cf-button
                        color="primary"
                        variant="solid"
                        size="md"
                        onClick={createProfile(
                          {
                            name: uiState("profileDraftName"),
                            avatar: uiState("profileDraftAvatar", "🙂"),
                            bio: uiState("profileDraftBio"),
                          },
                          {
                            clearUiState: [
                              "profileDraftName",
                              "profileDraftBio",
                            ],
                          },
                        )}
                      >
                        Create #profile
                      </cf-button>
                    </cf-hstack>
                  </cf-vstack>
                </cf-card>
              )
              : (
                <cf-each view={currentViewerProfile} key="principalDid">
                  {(profile: ViewRow<typeof currentViewerProfile>) => (
                    <cf-card>
                      <cf-vstack gap="3">
                        <cf-hstack justify="between" align="center" gap="3">
                          <cf-hstack
                            gap="3"
                            align="center"
                            className="cf-grow"
                          >
                            <cf-avatar
                              src={profile.avatar}
                              name={profile.name}
                              size="lg"
                            />
                            <cf-vstack gap="1" align="start">
                              <h2>{profile.name}</h2>
                              <cf-badge
                                variant="outline"
                                color="neutral"
                                size="sm"
                              >
                                {profile.principalDid}
                              </cf-badge>
                            </cf-vstack>
                          </cf-hstack>
                          {uiState("editingProfile") === "1"
                            ? (
                              <cf-button
                                color="neutral"
                                variant="outline"
                                size="sm"
                                onClick={setUiState({ editingProfile: "0" })}
                              >
                                Cancel
                              </cf-button>
                            )
                            : (
                              <cf-button
                                color="neutral"
                                variant="outline"
                                size="sm"
                                onClick={setUiState({
                                  editingProfile: "1",
                                  editProfileName: profile.name,
                                  editProfileAvatar: profile.avatar,
                                  editProfileBio: profile.bio,
                                })}
                              >
                                Edit Profile
                              </cf-button>
                            )}
                        </cf-hstack>
                        {profile.bio
                          ? <p>{profile.bio}</p>
                          : <p className="cf-muted">No bio added yet.</p>}
                        {uiState("editingProfile") === "1" && (
                          <cf-vstack gap="2">
                            <cf-hstack gap="2" align="center">
                              <cf-input
                                placeholder="Avatar emoji"
                                value={uiState("editProfileAvatar")}
                                oncf-input={bindUiState("editProfileAvatar")}
                              />
                              <cf-input
                                placeholder="Display name"
                                value={uiState("editProfileName")}
                                oncf-input={bindUiState("editProfileName")}
                              />
                            </cf-hstack>
                            <cf-textarea
                              rows={3}
                              placeholder="Bio"
                              value={uiState("editProfileBio")}
                              oncf-input={bindUiState("editProfileBio")}
                            />
                            <cf-hstack gap="2" align="center">
                              <cf-button
                                color="primary"
                                variant="solid"
                                size="sm"
                                onClick={editProfile(
                                  {
                                    name: uiState("editProfileName"),
                                    avatar: uiState("editProfileAvatar"),
                                    bio: uiState("editProfileBio"),
                                  },
                                  {
                                    setUiStateAfter: { editingProfile: "0" },
                                  },
                                )}
                              >
                                Save Profile
                              </cf-button>
                            </cf-hstack>
                          </cf-vstack>
                        )}
                      </cf-vstack>
                    </cf-card>
                  )}
                </cf-each>
              )}

            {viewCount(currentViewerProfile) > 0 && (
              <cf-card>
                <cf-vstack gap="3">
                  <h3>External Links</h3>
                  <cf-vstack gap="2">
                    <cf-each
                      view={viewerExternalLinks}
                      key="id"
                      empty={
                        <p className="cf-muted">
                          No external links attached yet.
                        </p>
                      }
                    >
                      {(link: ViewRow<typeof viewerExternalLinks>) => (
                        <cf-hstack justify="between" align="center" gap="3">
                          <a href={link.url} target="_blank" rel="noreferrer">
                            {link.label}
                          </a>
                          <cf-button
                            color="danger"
                            variant="outline"
                            size="xs"
                            onClick={removeExternalLink({ linkId: link.id })}
                          >
                            Remove
                          </cf-button>
                        </cf-hstack>
                      )}
                    </cf-each>
                  </cf-vstack>
                  <cf-hstack gap="2" align="center">
                    <cf-input
                      placeholder="Label (e.g. GitHub)"
                      value={uiState("newLinkLabel")}
                      oncf-input={bindUiState("newLinkLabel")}
                    />
                    <cf-input
                      placeholder="https://..."
                      value={uiState("newLinkUrl")}
                      oncf-input={bindUiState("newLinkUrl")}
                    />
                    <cf-button
                      color="primary"
                      variant="solid"
                      size="md"
                      onClick={addExternalLink(
                        {
                          label: uiState("newLinkLabel"),
                          url: uiState("newLinkUrl"),
                        },
                        {
                          clearUiState: ["newLinkLabel", "newLinkUrl"],
                        },
                      )}
                    >
                      Add Link
                    </cf-button>
                  </cf-hstack>
                </cf-vstack>
              </cf-card>
            )}

            <cf-card>
              <cf-vstack gap="2">
                <h3>Verified External Identities</h3>
                <cf-each
                  view={viewerVerifiedIdentities}
                  key="id"
                  empty={
                    <p className="cf-muted">
                      No Loom-verified external identity claims yet.
                    </p>
                  }
                >
                  {(claim: ViewRow<typeof viewerVerifiedIdentities>) => (
                    <cf-hstack justify="between" align="center" gap="3">
                      <cf-hstack gap="2" align="center">
                        <cf-badge variant="outline" color="primary" size="sm">
                          {claim.claimType}
                        </cf-badge>
                        <strong>{claim.claimValue}</strong>
                      </cf-hstack>
                      <span className="cf-muted">{claim.issuerDid}</span>
                    </cf-hstack>
                  )}
                </cf-each>
              </cf-vstack>
            </cf-card>

            <cf-card data-ui-pattern={PRIVATE_INBOX_REFUSAL_SURFACE}>
              <cf-vstack gap="2">
                <cf-hstack justify="between" align="center" gap="3">
                  <h3>OwnerPrivate ShareInbox ({viewCount(inboxView)})</h3>
                  {viewCount(inboxView) > 0 && (
                    <cf-button
                      color="danger"
                      variant="outline"
                      size="sm"
                      onClick={replaceRefusedPrivateInbox({})}
                    >
                      Clear Private Inbox
                    </cf-button>
                  )}
                </cf-hstack>
                <cf-each
                  view={inboxView}
                  key="id"
                  empty={
                    <p className="cf-muted">
                      Your private ShareInbox is empty.
                    </p>
                  }
                >
                  {(offer: ViewRow<typeof inboxView>) => (
                    <cf-hstack justify="between" align="center" gap="3">
                      <cf-vstack gap="1" align="start" className="cf-grow">
                        <cf-hstack gap="2" align="center" wrap>
                          <strong>{offer.title}</strong>
                          <cf-badge variant="outline" color="neutral" size="xs">
                            {offer.kind}
                          </cf-badge>
                          <cf-badge
                            variant="outline"
                            color={offer.status === "accepted"
                              ? "primary"
                              : "neutral"}
                            size="xs"
                          >
                            {offer.status}
                          </cf-badge>
                        </cf-hstack>
                        <span className="cf-muted">
                          From {offer.fromPrincipalDid} · {offer.resourceId}
                        </span>
                      </cf-vstack>
                      {offer.status === "pending" && (
                        <cf-hstack gap="2" align="center">
                          <cf-button
                            color="primary"
                            variant="solid"
                            size="sm"
                            onClick={acceptInboxOffer({ offerId: offer.id })}
                          >
                            Accept
                          </cf-button>
                          <cf-button
                            color="neutral"
                            variant="outline"
                            size="sm"
                            onClick={dismissInboxOffer({ offerId: offer.id })}
                          >
                            Dismiss
                          </cf-button>
                        </cf-hstack>
                      )}
                    </cf-hstack>
                  )}
                </cf-each>
              </cf-vstack>
            </cf-card>

            <cf-card>
              <cf-vstack gap="3">
                <h3>Space #profile Directory ({viewCount(allProfilesView)})</h3>
                <cf-vstack gap="2">
                  <cf-each
                    view={allProfilesView}
                    key="principalDid"
                    empty={
                      <p className="cf-muted">
                        No public #profile faces published in this space yet.
                      </p>
                    }
                  >
                    {(member: ViewRow<typeof allProfilesView>) => (
                      <cf-hstack justify="between" align="center" gap="3">
                        <cf-hstack
                          gap="3"
                          align="center"
                          className="cf-grow"
                        >
                          <cf-avatar
                            src={member.avatar}
                            name={member.name}
                            size="md"
                          />
                          <cf-vstack gap="0" align="start">
                            <strong>{member.name}</strong>
                            {member.bio && (
                              <span className="cf-muted">{member.bio}</span>
                            )}
                          </cf-vstack>
                        </cf-hstack>
                        <cf-badge variant="outline" color="neutral" size="sm">
                          {member.principalDid}
                        </cf-badge>
                      </cf-hstack>
                    )}
                  </cf-each>
                </cf-vstack>
              </cf-vstack>
            </cf-card>
          </cf-vstack>
        </cf-screen>
      </cf-theme>
    ),
    profileFaces,
    allProfilesView,
    currentViewerProfile,
    viewerExternalLinks,
    viewerVerifiedIdentities,
    inboxView,
  };
});
