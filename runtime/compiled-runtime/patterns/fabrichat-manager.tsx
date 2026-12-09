/**
 * Pure untrusted `FabriChatManager` pattern module compiled ahead-of-time via
 * `compilePatternSource()` into a zero-legacy `PlanBundle` with
 * `<TrustedSurface>` `ChatStartSurface` and per-user `.uhot` `UserCatalog`.
 */

import {
  assert,
  type CapHandle,
  capHandleId,
  defineHandler,
  defineRelation,
  defineView,
  isNull,
  mintCap,
  NAME,
  pattern,
  scan,
  strTrim,
  UI,
  wish,
} from "../src/stdlib/pattern-dsl.ts";

export const CHAT_START_SURFACE = "ChatStartSurface";
export const CHAT_START_ACTION = "ChatStart";

/** Shared room directory relation keyed by opaque `of:fid1:...` `roomId`. */
export const Rooms = defineRelation("rooms", {
  relationId: 20,
  primaryKey: "roomId",
  writeAuthorizedPrincipals: ["*"],
  stampAuthoredByCaller: true,
  columns: {
    roomId: "utf8",
    roomSpaceDid: "utf8",
    roomCap: "cap_read",
    slug: "utf8",
    title: "utf8",
    kind: "utf8",
    joinable: "bool",
    requiresTeamEng: "bool",
    ownersMayObliterate: "bool",
    ownerDid: "utf8",
    createdAt: "utf8",
  },
});

/** Immutable `StoredAbout` room metadata written once at room creation. */
export const RoomAbout = defineRelation("roomAbout", {
  relationId: 21,
  primaryKey: "roomId",
  writeAuthorizedPrincipals: ["*"],
  stampAuthoredByCaller: true,
  columns: {
    roomId: "utf8",
    spaceDid: "utf8",
    kind: "utf8",
    joinable: "bool",
    ownersMayObliterate: "bool",
  },
});

/** Composite `(roomId, principalDid)` per-room `SpaceAccess` membership table. */
export const RoomMembers = defineRelation("roomMembers", {
  relationId: 22,
  primaryKey: "memberKey",
  writeAuthorizedPrincipals: ["*"],
  stampAuthoredByCaller: true,
  columns: {
    memberKey: "utf8",
    roomId: "utf8",
    principalDid: "utf8",
    accessLevel: "utf8",
  },
});

/** Isolated `owner-private` per-user `.uhot` room catalog relation. */
export const UserCatalog = defineRelation("userCatalog", {
  relationId: 23,
  primaryKey: "catalogKey",
  confidentiality: "owner-private",
  writeAuthorizedPrincipals: ["*"],
  ownerColumn: "principalDid",
  recipientColumn: "principalDid",
  stampAuthoredByCaller: true,
  columns: {
    catalogKey: "utf8",
    principalDid: "utf8",
    roomId: "utf8",
    roomCap: "cap_read",
    state: "utf8",
    lastTitle: "utf8",
  },
});

/** Creates a standalone group room under `ChatStartSurface` / `ChatStart`. */
export const createRoom = defineHandler(
  "createRoom",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "spaceDid", kind: "utf8", systemBinding: "spaceDid" },
      { name: "title", kind: "utf8" },
      { name: "slug", kind: "utf8" },
      { name: "joinable", kind: "bool" },
      { name: "requiresTeamEng", kind: "bool" },
      { name: "ownersMayObliterate", kind: "bool" },
      { name: "createdAt", kind: "utf8" },
      { name: "seedCap", kind: "cap_read", optional: true },
    ],
    returnType: "utf8",
    trustedSurface: {
      surfaceId: CHAT_START_SURFACE,
      actionId: CHAT_START_ACTION,
    },
  },
  ({
    callerDid,
    spaceDid,
    title,
    slug,
    joinable,
    requiresTeamEng,
    ownersMayObliterate,
    createdAt,
    seedCap,
  }) => {
    const cleanTitle = strTrim(title);
    assert(
      cleanTitle.length > 0,
      "EMPTY_ROOM_TITLE",
      "Group room title cannot be empty",
    );

    let roomCap: CapHandle<"read" | "write"> = mintCap(
      spaceDid,
      "room:group",
      "read",
    );
    if (!isNull(seedCap)) {
      roomCap = seedCap;
    }
    const roomId = capHandleId(roomCap);
    const roomSpaceDid = "did:key:space:fabrichat-room:" + roomId;

    RoomAbout.set(roomId, {
      roomId,
      spaceDid: roomSpaceDid,
      kind: "group",
      joinable,
      ownersMayObliterate,
    });
    Rooms.set(roomId, {
      roomId,
      roomSpaceDid,
      roomCap,
      slug,
      title: cleanTitle,
      kind: "group",
      joinable,
      requiresTeamEng,
      ownersMayObliterate,
      ownerDid: callerDid,
      createdAt,
    });
    const ownerMemberKey = roomId + "\u0000" + callerDid;
    RoomMembers.set(ownerMemberKey, {
      memberKey: ownerMemberKey,
      roomId,
      principalDid: callerDid,
      accessLevel: "OWNER",
    });
    const catalogKey = callerDid + ":" + roomId;
    UserCatalog.set(
      catalogKey,
      {
        catalogKey,
        principalDid: callerDid,
        roomId,
        roomCap,
        state: "saved",
        lastTitle: cleanTitle,
      },
      2,
    );
    return roomId;
  },
);

/** Opens a 1:1 `"direct"` room under `ChatStartSurface` / `ChatStart`. */
export const openDirectRoom = defineHandler(
  "openDirectRoom",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "spaceDid", kind: "utf8", systemBinding: "spaceDid" },
      { name: "counterpartDid", kind: "utf8" },
      { name: "title", kind: "utf8" },
      { name: "slug", kind: "utf8" },
      { name: "createdAt", kind: "utf8" },
      { name: "seedCap", kind: "cap_read", optional: true },
    ],
    returnType: "utf8",
    trustedSurface: {
      surfaceId: CHAT_START_SURFACE,
      actionId: CHAT_START_ACTION,
    },
  },
  ({
    callerDid,
    spaceDid,
    counterpartDid,
    title,
    slug,
    createdAt,
    seedCap,
  }) => {
    assert(
      callerDid !== counterpartDid,
      "SELF_DM_FORBIDDEN",
      "Cannot start a 1:1 DM with yourself",
    );
    let roomCap: CapHandle<"read" | "write"> = mintCap(
      spaceDid,
      "room:direct",
      "read",
    );
    if (!isNull(seedCap)) {
      roomCap = seedCap;
    }
    const roomId = capHandleId(roomCap);
    const roomSpaceDid = "did:key:space:fabrichat-room:" + roomId;

    RoomAbout.set(roomId, {
      roomId,
      spaceDid: roomSpaceDid,
      kind: "direct",
      joinable: false,
      ownersMayObliterate: false,
    });
    Rooms.set(roomId, {
      roomId,
      roomSpaceDid,
      roomCap,
      slug,
      title,
      kind: "direct",
      joinable: false,
      requiresTeamEng: false,
      ownersMayObliterate: false,
      ownerDid: callerDid,
      createdAt,
    });

    const callerMemberKey = roomId + "\u0000" + callerDid;
    RoomMembers.set(callerMemberKey, {
      memberKey: callerMemberKey,
      roomId,
      principalDid: callerDid,
      accessLevel: "OWNER",
    });
    const peerMemberKey = roomId + "\u0000" + counterpartDid;
    RoomMembers.set(peerMemberKey, {
      memberKey: peerMemberKey,
      roomId,
      principalDid: counterpartDid,
      accessLevel: "OWNER",
    });

    const catalogKey = callerDid + ":" + roomId;
    UserCatalog.set(
      catalogKey,
      {
        catalogKey,
        principalDid: callerDid,
        roomId,
        roomCap,
        state: "saved",
        lastTitle: title,
      },
      2,
    );
    return roomId;
  },
);

/** Writes `saved` / `archived` state into the caller's `.uhot` `UserCatalog`. */
export const setCatalogState = defineHandler(
  "setCatalogState",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "roomId", kind: "utf8" },
      { name: "roomCap", kind: "cap_read" },
      { name: "state", kind: "utf8" },
      { name: "lastTitle", kind: "utf8" },
    ],
    returnType: "utf8",
    ownerKeyParam: "callerDid",
  },
  ({ callerDid, roomId, roomCap, state, lastTitle }) => {
    const effectiveState = state === "archived" ? "archived" : "saved";
    const catalogKey = callerDid + ":" + roomId;
    UserCatalog.set(
      catalogKey,
      {
        catalogKey,
        principalDid: callerDid,
        roomId,
        roomCap,
        state: effectiveState,
        lastTitle,
      },
      2,
    );
    return catalogKey;
  },
);

/** Bounded `O(K)` room directory view (`K = 50`). */
export const activeRoomsWindow = defineView(
  "activeRoomsWindow",
  scan(Rooms).topK("createdAt", "desc", 50),
);

/** Owner-isolated per-user catalog view evaluated against `.uhot` `user_cur`. */
export const userCatalogView = defineView(
  "userCatalogView",
  scan(UserCatalog).topK("roomId", "asc", 200),
);

export default pattern(() => {
  const profileWish = wish({ query: "#profile" });

  return {
    [NAME]: "FabriChat",
    [UI]: (
      <cf-theme>
        <cf-screen
          data-ui-pattern={CHAT_START_SURFACE}
          data-ui-event-integrity={CHAT_START_SURFACE}
          data-ui-action={CHAT_START_ACTION}
        >
          <cf-profile-badge $profile={profileWish.result} />
          <cf-button onClick={createRoom()}>New Group Chat</cf-button>
          <section data-view={activeRoomsWindow ? "activeRoomsWindow" : ""} />
        </cf-screen>
      </cf-theme>
    ),
    activeRoomsWindow,
    userCatalogView,
  };
});
