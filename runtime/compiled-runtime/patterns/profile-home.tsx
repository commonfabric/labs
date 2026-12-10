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
      { name: "avatar", kind: "utf8" },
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

    const trimmedAvatar = strTrim(avatar);
    const cleanAvatar = trimmedAvatar.length > 0 ? trimmedAvatar : "🙂";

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
    ],
    returnType: "utf8",
  },
  ({ callerDid, nowIso, ownerDid, name, avatar, bio, picture }) => {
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
    if (!isNull(avatar)) {
      const trimmedAvatar = strTrim(avatar);
      nextAvatar = trimmedAvatar.length > 0 ? trimmedAvatar : existing.avatar;
    }

    let nextBio = existing.bio;
    if (!isNull(bio)) {
      nextBio = strTrim(bio);
    }

    if (!isNull(picture)) {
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
    } else if (!isNull(existing.picture)) {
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
          status: "accepted",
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
          status: "accepted",
          deliveredAt: cur.deliveredAt,
        },
        OWNER_PRIVATE_CONF,
      );
    }
    return cleanId;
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
          status: "dismissed",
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
          status: "dismissed",
          deliveredAt: cur.deliveredAt,
        },
        OWNER_PRIVATE_CONF,
      );
    }
    return cleanId;
  },
);

/**
 * Scans and clears all `OwnerPrivate` inbox rows for `callerDid` directly
 * inside `.wasm` when attested by `PrivateInboxRefusalSurface`.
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
    const keysNl = Inbox.keys("", 1000);
    const count = strSplitCount(keysNl, "\n");
    let removed = 0;
    for (let i = 0; i < count; i++) {
      const id = strSplitAt(keysNl, "\n", i);
      if (id.length > 0) {
        Inbox.delete(id, OWNER_PRIVATE_CONF);
        removed = removed + 1;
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
      <div
        className="cf-screen"
        data-ui-pattern={PROFILE_HOME_OWNER_SURFACE}
      >
        <div className="cf-stack">
          {viewCount(currentViewerProfile) === 0
            ? (
              <div className="cf-card">
                <div className="cf-stack">
                  <h2>Create your #profile</h2>
                  <p className="cf-muted">
                    Set up your verified identity face to join Lunch Poll,
                    FabriChat rooms, and Topics discussions.
                  </p>
                  <div className="cf-row">
                    <input
                      className="cf-input"
                      placeholder="Avatar (e.g. 🙂)"
                      value={uiState("profileDraftAvatar", "🙂")}
                      onChange={bindUiState("profileDraftAvatar")}
                    />
                    <input
                      className="cf-input"
                      placeholder="Display name"
                      value={uiState("profileDraftName")}
                      onChange={bindUiState("profileDraftName")}
                    />
                  </div>
                  <textarea
                    className="cf-input"
                    placeholder="Short bio"
                    value={uiState("profileDraftBio")}
                    onChange={bindUiState("profileDraftBio")}
                  />
                  <div className="cf-row">
                    <button
                      type="button"
                      className="cf-btn cf-btn-primary"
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
                    </button>
                  </div>
                </div>
              </div>
            )
            : (
              <cf-each view={currentViewerProfile} key="principalDid">
                {(profile: ViewRow<typeof currentViewerProfile>) => (
                  <div className="cf-card">
                    <div className="cf-stack">
                      <div className="cf-row cf-row-between">
                        <div className="cf-row">
                          <span className="cf-avatar">{profile.avatar}</span>
                          <div className="cf-stack">
                            <h2>{profile.name}</h2>
                            <span className="cf-pill">
                              {profile.principalDid}
                            </span>
                          </div>
                        </div>
                        {uiState("editingProfile") === "1"
                          ? (
                            <button
                              type="button"
                              className="cf-btn"
                              onClick={setUiState({ editingProfile: "0" })}
                            >
                              Cancel
                            </button>
                          )
                          : (
                            <button
                              type="button"
                              className="cf-btn"
                              onClick={setUiState({
                                editingProfile: "1",
                                editProfileName: profile.name,
                                editProfileAvatar: profile.avatar,
                                editProfileBio: profile.bio,
                              })}
                            >
                              Edit Profile
                            </button>
                          )}
                      </div>
                      {profile.bio
                        ? <p>{profile.bio}</p>
                        : <p className="cf-muted">No bio added yet.</p>}
                      {uiState("editingProfile") === "1" && (
                        <div className="cf-stack">
                          <div className="cf-row">
                            <input
                              className="cf-input"
                              placeholder="Avatar emoji"
                              value={uiState("editProfileAvatar")}
                              onChange={bindUiState("editProfileAvatar")}
                            />
                            <input
                              className="cf-input"
                              placeholder="Display name"
                              value={uiState("editProfileName")}
                              onChange={bindUiState("editProfileName")}
                            />
                          </div>
                          <textarea
                            className="cf-input"
                            placeholder="Bio"
                            value={uiState("editProfileBio")}
                            onChange={bindUiState("editProfileBio")}
                          />
                          <div className="cf-row">
                            <button
                              type="button"
                              className="cf-btn cf-btn-primary"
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
                            </button>
                          </div>
                        </div>
                      )}
                    </div>
                  </div>
                )}
              </cf-each>
            )}

          {viewCount(currentViewerProfile) > 0 && (
            <div className="cf-card">
              <div className="cf-stack">
                <h3>External Links</h3>
                <cf-each
                  view={viewerExternalLinks}
                  key="id"
                  empty={
                    <p className="cf-muted">No external links attached yet.</p>
                  }
                >
                  {(link: ViewRow<typeof viewerExternalLinks>) => (
                    <div className="cf-row cf-row-between">
                      <a href={link.url} target="_blank" rel="noreferrer">
                        {link.label}
                      </a>
                      <button
                        type="button"
                        className="cf-btn cf-btn-sm"
                        onClick={removeExternalLink({ linkId: link.id })}
                      >
                        Remove
                      </button>
                    </div>
                  )}
                </cf-each>
                <div className="cf-row">
                  <input
                    className="cf-input"
                    placeholder="Label (e.g. GitHub)"
                    value={uiState("newLinkLabel")}
                    onChange={bindUiState("newLinkLabel")}
                  />
                  <input
                    className="cf-input"
                    placeholder="https://..."
                    value={uiState("newLinkUrl")}
                    onChange={bindUiState("newLinkUrl")}
                  />
                  <button
                    type="button"
                    className="cf-btn"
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
                  </button>
                </div>
              </div>
            </div>
          )}

          <div className="cf-card">
            <div className="cf-stack">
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
                  <div className="cf-row cf-row-between">
                    <div className="cf-row">
                      <span className="cf-pill">{claim.claimType}</span>
                      <strong>{claim.claimValue}</strong>
                    </div>
                    <span className="cf-muted">{claim.issuerDid}</span>
                  </div>
                )}
              </cf-each>
            </div>
          </div>

          <div
            className="cf-card"
            data-ui-pattern={PRIVATE_INBOX_REFUSAL_SURFACE}
          >
            <div className="cf-stack">
              <div className="cf-row cf-row-between">
                <h3>OwnerPrivate ShareInbox ({viewCount(inboxView)})</h3>
                {viewCount(inboxView) > 0 && (
                  <button
                    type="button"
                    className="cf-btn cf-btn-sm"
                    onClick={replaceRefusedPrivateInbox({})}
                  >
                    Clear Private Inbox
                  </button>
                )}
              </div>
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
                  <div className="cf-row cf-row-between">
                    <div className="cf-stack">
                      <div className="cf-row">
                        <strong>{offer.title}</strong>
                        <span className="cf-pill">{offer.kind}</span>
                        <span className="cf-pill">{offer.status}</span>
                      </div>
                      <span className="cf-muted">
                        From {offer.fromPrincipalDid} · {offer.resourceId}
                      </span>
                    </div>
                    {offer.status === "pending" && (
                      <div className="cf-row">
                        <button
                          type="button"
                          className="cf-btn cf-btn-primary cf-btn-sm"
                          onClick={acceptInboxOffer({ offerId: offer.id })}
                        >
                          Accept
                        </button>
                        <button
                          type="button"
                          className="cf-btn cf-btn-sm"
                          onClick={dismissInboxOffer({ offerId: offer.id })}
                        >
                          Dismiss
                        </button>
                      </div>
                    )}
                  </div>
                )}
              </cf-each>
            </div>
          </div>

          <div className="cf-card">
            <div className="cf-stack">
              <h3>Space #profile Directory ({viewCount(allProfilesView)})</h3>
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
                  <div className="cf-row cf-row-between">
                    <div className="cf-row">
                      <span className="cf-avatar">{member.avatar}</span>
                      <div className="cf-stack">
                        <strong>{member.name}</strong>
                        {member.bio && (
                          <span className="cf-muted">{member.bio}</span>
                        )}
                      </div>
                    </div>
                    <span className="cf-pill">{member.principalDid}</span>
                  </div>
                )}
              </cf-each>
            </div>
          </div>
        </div>
      </div>
    ),
    profileFaces,
    allProfilesView,
    currentViewerProfile,
    viewerExternalLinks,
    viewerVerifiedIdentities,
    inboxView,
  };
});
