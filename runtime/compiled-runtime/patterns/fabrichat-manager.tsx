/**
 * Self-contained Common Fabric `FabriChatManager` room directory and `.uhot`
 * personal catalog pattern module compiled ahead-of-time via
 * `compilePatternSource()` into a `PlanBundle` with `<TrustedSurface>`
 * `ChatStartSurface`, CFC `team-eng` room clearance, and `#profile` face joins.
 */

import {
  assert,
  bindUiState,
  callerHasClearance,
  capHandleId,
  type CompiledViewRef,
  defineConfClass,
  defineHandler,
  defineRelation,
  defineView,
  defineWishRelation,
  isNull,
  mintCap,
  NAME,
  pattern,
  scan,
  setUiState,
  strReplaceAll,
  strToLower,
  strTrim,
  UI,
  uiState,
  wish,
} from "../src/stdlib/pattern-dsl.ts";

/** Trusted surface identifier for creating group or direct rooms. */
export const CHAT_START_SURFACE = "ChatStartSurface";

/** Trusted action identifier for starting a room. */
export const CHAT_START_ACTION = "ChatStart";

/** Engineering team confidentiality class (`team-eng`). */
export const TEAM_CONF = defineConfClass(1, ["team-eng"]);

/** Personal isolated `.uhot` catalog confidentiality class (`owner-private`). */
export const OWNER_PRIVATE_CONF = defineConfClass(2, ["owner-private"]);

/** Combined team and personal `.uhot` confidentiality class. */
export const TEAM_OWNER_PRIVATE_CONF = defineConfClass(3, [
  "team-eng",
  "owner-private",
]);

const ROOM_SEQ_KEY = "room_seq";

type ViewRow<V> = V extends CompiledViewRef<infer R> ? R : never;

/** Cross-space `#profile` face directory imported from `profile-home.tsx`. */
export const WishedProfiles = defineWishRelation("wishedProfiles", {
  spaceAlias: "#profile",
  wishQuery: "#profile",
  viewName: "profileFaces",
  primaryKey: "principalDid",
  columns: {
    profileId: "utf8",
    principalDid: "utf8",
    name: "utf8",
    avatar: "utf8",
    bio: "utf8",
  },
});

const ChatCounters = defineRelation("chatCounters", {
  relationId: 28,
  primaryKey: "counterKey",
  skipPolicy: "audited",
  writeAuthorizedPrincipals: ["*"],
  columns: {
    counterKey: "utf8",
    nextValue: "i64",
  },
});

/** Shared room directory relation keyed by `roomId`. */
export const Rooms = defineRelation("rooms", {
  relationId: 20,
  primaryKey: "roomId",
  skipPolicy: "audited",
  sharedPartitionMaxExistenceConfId: TEAM_CONF,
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
    requiresTeamOnly: "bool",
    ownersMayObliterate: "bool",
    ownerDid: "utf8",
    createdAt: "utf8",
    createdNsec: "i64",
  },
});

/** Per-room membership and `OWNER` / `WRITE` / `READ` / `REVOKED` role table. */
export const RoomMembers = defineRelation("roomMembers", {
  relationId: 22,
  primaryKey: "memberKey",
  skipPolicy: "audited",
  sharedPartitionMaxExistenceConfId: TEAM_CONF,
  writeAuthorizedPrincipals: ["*"],
  stampAuthoredByCaller: true,
  columns: {
    memberKey: "utf8",
    roomId: "utf8",
    memberDid: "utf8",
    accessLevel: "utf8",
    joinedAt: "utf8",
    catalogState: "utf8",
  },
});

/** Isolated `owner-private` per-user room catalog relation. */
export const UserCatalog = defineRelation("userCatalog", {
  relationId: 23,
  primaryKey: "catalogKey",
  skipPolicy: "audited",
  ownerColumn: "ownerDid",
  declaredConfId: OWNER_PRIVATE_CONF,
  sharedPartitionMaxExistenceConfId: TEAM_OWNER_PRIVATE_CONF,
  writeAuthorizedPrincipals: ["*"],
  stampAuthoredByCaller: true,
  columns: {
    catalogKey: "utf8",
    ownerDid: "utf8",
    roomId: "utf8",
    roomCap: "cap_read",
    state: "utf8",
    lastTitle: "utf8",
  },
});

/**
 * Helper for `createRoom()` and `openDirectRoom()`, which increments and
 * returns the monotonic room sequence counter at `counterKey`.
 */
function allocRoomCounter(counterKey: string): number {
  let nextValue = 1;
  if (ChatCounters.has(counterKey)) {
    nextValue = ChatCounters.get(counterKey).nextValue + 1;
  }
  ChatCounters.set(counterKey, { counterKey, nextValue }, 0);
  return nextValue;
}

/**
 * Helper for `visibleRoomsView`, which computes `actorDid`'s effective room
 * access level (`"OWNER"`, `"WRITE"`, `"READ"`, or `"NONE"`) inside `.wasm`.
 */
function effectiveAccessLevel(roomId: string, actorDid: string): string {
  let out = "NONE";
  if (roomId.length > 0 && actorDid.length > 0 && Rooms.has(roomId)) {
    const room = Rooms.get(roomId);
    const teamAllowed = !room.requiresTeamOnly || callerHasClearance(TEAM_CONF);
    if (teamAllowed) {
      const memberKey = roomId + ":" + actorDid;
      if (RoomMembers.has(memberKey)) {
        const level = RoomMembers.get(memberKey).accessLevel;
        if (level === "OWNER" || level === "WRITE" || level === "READ") {
          out = level;
        }
      } else if (room.joinable && room.kind !== "direct") {
        out = "WRITE";
      }
    }
  }
  return out;
}

/** Creates a group room (`ChatStartSurface` / `ChatStart`) inside `.wasm`. */
export const createRoom = defineHandler(
  "createRoom",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "spaceDid", kind: "utf8", systemBinding: "spaceDid" },
      { name: "nowNsec", kind: "i64", systemBinding: "nowNsec" },
      { name: "nowIso", kind: "utf8", systemBinding: "nowIso" },
      { name: "title", kind: "utf8" },
      { name: "roomId", kind: "utf8", optional: true },
      { name: "slug", kind: "utf8", optional: true },
      { name: "joinable", kind: "bool", optional: true },
      { name: "requiresTeamOnly", kind: "bool", optional: true },
      { name: "ownersMayObliterate", kind: "bool", optional: true },
    ],
    returnType: "utf8",
    maxFuel: 40_000,
    trustedSurface: {
      surfaceId: CHAT_START_SURFACE,
      actionId: CHAT_START_ACTION,
    },
  },
  ({
    callerDid,
    spaceDid,
    nowNsec,
    nowIso,
    title,
    roomId,
    slug,
    joinable,
    requiresTeamOnly,
    ownersMayObliterate,
  }) => {
    const cleanTitle = strTrim(title);
    assert(
      cleanTitle.length > 0,
      "EMPTY_ROOM_TITLE",
      "Group room title cannot be empty",
    );

    const isTeam = !isNull(requiresTeamOnly) && requiresTeamOnly;
    if (isTeam) {
      assert(
        callerHasClearance(TEAM_CONF),
        "CFC_CLEARANCE_DENIED",
        "Team clearance is required to create a team-only room",
      );
    }

    const roomCap = mintCap(spaceDid, "room:group", "read");
    const resolvedRoomId = !isNull(roomId) && strTrim(roomId).length > 0
      ? strTrim(roomId)
      : capHandleId(roomCap);
    assert(
      !Rooms.has(resolvedRoomId),
      "DUPLICATE_ROOM_ID",
      "Room ID already exists",
    );

    const resolvedSlug = !isNull(slug) && strTrim(slug).length > 0
      ? strTrim(slug)
      : strToLower(strReplaceAll(cleanTitle, " ", "-"));
    const isJoinable = isNull(joinable) ? true : joinable;
    const mayObliterate = isNull(ownersMayObliterate)
      ? true
      : ownersMayObliterate;
    const createdNsec = nowNsec + allocRoomCounter(ROOM_SEQ_KEY);
    const roomSpaceDid = spaceDid + ":room:" + resolvedRoomId;
    const ownerMemberKey = resolvedRoomId + ":" + callerDid;

    if (isTeam) {
      Rooms.set(
        resolvedRoomId,
        {
          roomId: resolvedRoomId,
          roomSpaceDid,
          roomCap,
          slug: resolvedSlug,
          title: cleanTitle,
          kind: "group",
          joinable: isJoinable,
          requiresTeamOnly: true,
          ownersMayObliterate: mayObliterate,
          ownerDid: callerDid,
          createdAt: nowIso,
          createdNsec,
        },
        TEAM_CONF,
      );
      RoomMembers.set(
        ownerMemberKey,
        {
          memberKey: ownerMemberKey,
          roomId: resolvedRoomId,
          memberDid: callerDid,
          accessLevel: "OWNER",
          joinedAt: nowIso,
          catalogState: "saved",
        },
        TEAM_CONF,
      );
    } else {
      Rooms.set(
        resolvedRoomId,
        {
          roomId: resolvedRoomId,
          roomSpaceDid,
          roomCap,
          slug: resolvedSlug,
          title: cleanTitle,
          kind: "group",
          joinable: isJoinable,
          requiresTeamOnly: false,
          ownersMayObliterate: mayObliterate,
          ownerDid: callerDid,
          createdAt: nowIso,
          createdNsec,
        },
        0,
      );
      RoomMembers.set(
        ownerMemberKey,
        {
          memberKey: ownerMemberKey,
          roomId: resolvedRoomId,
          memberDid: callerDid,
          accessLevel: "OWNER",
          joinedAt: nowIso,
          catalogState: "saved",
        },
        0,
      );
    }

    const catalogKey = callerDid + ":" + resolvedRoomId;
    if (isTeam) {
      UserCatalog.set(
        catalogKey,
        {
          catalogKey,
          ownerDid: callerDid,
          roomId: resolvedRoomId,
          roomCap,
          state: "saved",
          lastTitle: cleanTitle,
        },
        TEAM_OWNER_PRIVATE_CONF,
      );
    } else {
      UserCatalog.set(
        catalogKey,
        {
          catalogKey,
          ownerDid: callerDid,
          roomId: resolvedRoomId,
          roomCap,
          state: "saved",
          lastTitle: cleanTitle,
        },
        OWNER_PRIVATE_CONF,
      );
    }
    return resolvedRoomId;
  },
);

/** Opens a 1:1 `"direct"` room (`ChatStartSurface` / `ChatStart`) in `.wasm`. */
export const openDirectRoom = defineHandler(
  "openDirectRoom",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "spaceDid", kind: "utf8", systemBinding: "spaceDid" },
      { name: "nowNsec", kind: "i64", systemBinding: "nowNsec" },
      { name: "nowIso", kind: "utf8", systemBinding: "nowIso" },
      { name: "counterpartDid", kind: "utf8" },
      { name: "title", kind: "utf8", optional: true },
      { name: "roomId", kind: "utf8", optional: true },
      { name: "slug", kind: "utf8", optional: true },
    ],
    returnType: "utf8",
    maxFuel: 40_000,
    trustedSurface: {
      surfaceId: CHAT_START_SURFACE,
      actionId: CHAT_START_ACTION,
    },
  },
  ({
    callerDid,
    spaceDid,
    nowNsec,
    nowIso,
    counterpartDid,
    title,
    roomId,
    slug,
  }) => {
    const cleanPeer = strTrim(counterpartDid);
    assert(
      cleanPeer.length > 0 && callerDid !== cleanPeer,
      "SELF_DM_FORBIDDEN",
      "Cannot start a 1:1 DM with yourself",
    );

    const roomCap = mintCap(spaceDid, "room:direct", "read");
    const resolvedRoomId = !isNull(roomId) && strTrim(roomId).length > 0
      ? strTrim(roomId)
      : capHandleId(roomCap);
    assert(
      !Rooms.has(resolvedRoomId),
      "DUPLICATE_ROOM_ID",
      "Room ID already exists",
    );

    const peerLabel = WishedProfiles.has(cleanPeer) &&
        strTrim(WishedProfiles.get(cleanPeer).name).length > 0
      ? WishedProfiles.get(cleanPeer).name
      : cleanPeer;
    const resolvedTitle = !isNull(title) && strTrim(title).length > 0
      ? strTrim(title)
      : "DM: " + peerLabel;
    const resolvedSlug = !isNull(slug) && strTrim(slug).length > 0
      ? strTrim(slug)
      : "dm-" + resolvedRoomId;
    const createdNsec = nowNsec + allocRoomCounter(ROOM_SEQ_KEY);
    const roomSpaceDid = spaceDid + ":room:" + resolvedRoomId;

    Rooms.set(
      resolvedRoomId,
      {
        roomId: resolvedRoomId,
        roomSpaceDid,
        roomCap,
        slug: resolvedSlug,
        title: resolvedTitle,
        kind: "direct",
        joinable: false,
        requiresTeamOnly: false,
        ownersMayObliterate: false,
        ownerDid: callerDid,
        createdAt: nowIso,
        createdNsec,
      },
      0,
    );

    const callerMemberKey = resolvedRoomId + ":" + callerDid;
    RoomMembers.set(
      callerMemberKey,
      {
        memberKey: callerMemberKey,
        roomId: resolvedRoomId,
        memberDid: callerDid,
        accessLevel: "OWNER",
        joinedAt: nowIso,
        catalogState: "saved",
      },
      0,
    );

    const peerMemberKey = resolvedRoomId + ":" + cleanPeer;
    RoomMembers.set(
      peerMemberKey,
      {
        memberKey: peerMemberKey,
        roomId: resolvedRoomId,
        memberDid: cleanPeer,
        accessLevel: "OWNER",
        joinedAt: nowIso,
        catalogState: "saved",
      },
      0,
    );

    const catalogKey = callerDid + ":" + resolvedRoomId;
    UserCatalog.set(
      catalogKey,
      {
        catalogKey,
        ownerDid: callerDid,
        roomId: resolvedRoomId,
        roomCap,
        state: "saved",
        lastTitle: resolvedTitle,
      },
      OWNER_PRIVATE_CONF,
    );
    return resolvedRoomId;
  },
);

/** Joins a joinable group room after verifying CFC clearance inside `.wasm`. */
export const joinJoinableRoom = defineHandler(
  "joinJoinableRoom",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "nowIso", kind: "utf8", systemBinding: "nowIso" },
      { name: "roomId", kind: "utf8" },
    ],
    returnType: "utf8",
  },
  ({ callerDid, nowIso, roomId }) => {
    const cleanRoomId = strTrim(roomId);
    assert(Rooms.has(cleanRoomId), "ROOM_NOT_FOUND", "Room not found");
    const room = Rooms.get(cleanRoomId);
    assert(
      room.joinable && room.kind !== "direct",
      "INVITE_ONLY",
      "Room is invite-only",
    );
    assert(
      !room.requiresTeamOnly || callerHasClearance(TEAM_CONF),
      "CFC_CLEARANCE_DENIED",
      "Room requires team clearance",
    );

    const memberKey = cleanRoomId + ":" + callerDid;
    if (RoomMembers.has(memberKey)) {
      assert(
        RoomMembers.get(memberKey).accessLevel !== "REVOKED",
        "ACCESS_REVOKED",
        "Membership in this room was revoked",
      );
    } else if (room.requiresTeamOnly) {
      RoomMembers.set(
        memberKey,
        {
          memberKey,
          roomId: cleanRoomId,
          memberDid: callerDid,
          accessLevel: "WRITE",
          joinedAt: nowIso,
          catalogState: "saved",
        },
        TEAM_CONF,
      );
    } else {
      RoomMembers.set(
        memberKey,
        {
          memberKey,
          roomId: cleanRoomId,
          memberDid: callerDid,
          accessLevel: "WRITE",
          joinedAt: nowIso,
          catalogState: "saved",
        },
        0,
      );
    }

    const catalogKey = callerDid + ":" + cleanRoomId;
    if (room.requiresTeamOnly) {
      UserCatalog.set(
        catalogKey,
        {
          catalogKey,
          ownerDid: callerDid,
          roomId: cleanRoomId,
          roomCap: room.roomCap,
          state: "saved",
          lastTitle: room.title,
        },
        TEAM_OWNER_PRIVATE_CONF,
      );
    } else {
      UserCatalog.set(
        catalogKey,
        {
          catalogKey,
          ownerDid: callerDid,
          roomId: cleanRoomId,
          roomCap: room.roomCap,
          state: "saved",
          lastTitle: room.title,
        },
        OWNER_PRIVATE_CONF,
      );
    }
    return cleanRoomId;
  },
);

/** Writes `"saved"` or `"archived"` into the caller's `.uhot` `UserCatalog`. */
export const setCatalogState = defineHandler(
  "setCatalogState",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "roomId", kind: "utf8" },
      { name: "state", kind: "utf8" },
      { name: "lastTitle", kind: "utf8", optional: true },
    ],
    returnType: "utf8",
    ownerKeyParam: "callerDid",
  },
  ({ callerDid, roomId, state, lastTitle }) => {
    const cleanRoomId = strTrim(roomId);
    assert(Rooms.has(cleanRoomId), "ROOM_NOT_FOUND", "Room not found");
    const room = Rooms.get(cleanRoomId);
    if (room.requiresTeamOnly) {
      assert(
        callerHasClearance(TEAM_CONF),
        "CFC_CLEARANCE_DENIED",
        "Room requires team clearance",
      );
    }
    assert(
      effectiveAccessLevel(cleanRoomId, callerDid) !== "NONE",
      "ROOM_ACCESS_DENIED",
      "Caller lacks access to update catalog state for this room",
    );

    const effectiveState = strTrim(state) === "archived" ? "archived" : "saved";
    const resolvedTitle = !isNull(lastTitle) && strTrim(lastTitle).length > 0
      ? strTrim(lastTitle)
      : room.title;
    const catalogKey = callerDid + ":" + cleanRoomId;
    if (room.requiresTeamOnly) {
      UserCatalog.set(
        catalogKey,
        {
          catalogKey,
          ownerDid: callerDid,
          roomId: cleanRoomId,
          roomCap: room.roomCap,
          state: effectiveState,
          lastTitle: resolvedTitle,
        },
        TEAM_OWNER_PRIVATE_CONF,
      );
    } else {
      UserCatalog.set(
        catalogKey,
        {
          catalogKey,
          ownerDid: callerDid,
          roomId: cleanRoomId,
          roomCap: room.roomCap,
          state: effectiveState,
          lastTitle: resolvedTitle,
        },
        OWNER_PRIVATE_CONF,
      );
    }
    return catalogKey;
  },
);

/** Viewer-scoped visible rooms view matching `effectiveAccessLevel` & catalog. */
export const visibleRoomsView = defineView(
  "visibleRoomsView",
  {
    params: [
      { name: "viewerDid", kind: "utf8", systemBinding: "viewerDid" },
      { name: "catalogFilter", kind: "utf8", optional: true },
    ],
  },
  (env) =>
    scan(Rooms)
      .filter((r) => {
        const accessible =
          effectiveAccessLevel(r.roomId, env.viewerDid) !== "NONE";
        const want = !isNull(env.catalogFilter) &&
            env.catalogFilter === "archived"
          ? "archived"
          : "saved";
        const catKey = env.viewerDid + ":" + r.roomId;
        const resolvedState = UserCatalog.has(catKey)
          ? UserCatalog.get(catKey).state
          : "saved";
        return accessible && resolvedState === want;
      })
      .map((r) => ({
        roomId: r.roomId,
        roomSpaceDid: r.roomSpaceDid,
        slug: r.slug,
        title: r.title,
        kind: r.kind,
        joinable: r.joinable,
        requiresTeamOnly: r.requiresTeamOnly,
        ownersMayObliterate: r.ownersMayObliterate,
        ownerDid: r.ownerDid,
        createdAt: r.createdAt,
        createdNsec: r.createdNsec,
      }))
      .topK("createdNsec", "desc", 50),
);

/**
 * Viewer-scoped bounded `O(K)` room directory view (`K = 50`) excluding foreign
 * non-joinable rooms and omitting `roomCap`.
 */
export const activeRoomsWindow = defineView(
  "activeRoomsWindow",
  {
    params: [
      { name: "viewerDid", kind: "utf8", systemBinding: "viewerDid" },
    ],
  },
  (env) =>
    scan(Rooms)
      .filter((r) => effectiveAccessLevel(r.roomId, env.viewerDid) !== "NONE")
      .map((r) => ({
        roomId: r.roomId,
        roomSpaceDid: r.roomSpaceDid,
        slug: r.slug,
        title: r.title,
        kind: r.kind,
        joinable: r.joinable,
        requiresTeamOnly: r.requiresTeamOnly,
        ownersMayObliterate: r.ownersMayObliterate,
        ownerDid: r.ownerDid,
        createdAt: r.createdAt,
        createdNsec: r.createdNsec,
      }))
      .topK("createdNsec", "desc", 50),
);

/** Owner-scoped per-user catalog view. */
export const userCatalogView = defineView(
  "userCatalogView",
  {
    params: [
      { name: "viewerDid", kind: "utf8", systemBinding: "viewerDid" },
    ],
  },
  (env) =>
    scan(UserCatalog)
      .filter((c) => c.ownerDid === env.viewerDid)
      .topK("roomId", "asc", 200),
);

export default pattern(() => {
  const profileWish = wish({ query: "#profile" });

  return {
    [NAME]: "FabriChatManager",
    [UI]: (
      <cf-theme>
        <div className="fabrichat-manager-shell">
          <cf-vstack gap="3">
            <cf-hstack justify="between" align="center" gap="3">
              <h2>FabriChat Directory</h2>
              <cf-profile-badge $profile={profileWish.result} />
            </cf-hstack>

            <cf-hstack gap="2" align="center">
              <cf-button
                size="sm"
                color={uiState("catalogFilter", "saved") === "saved"
                  ? "primary"
                  : "neutral"}
                variant={uiState("catalogFilter", "saved") === "saved"
                  ? "solid"
                  : "outline"}
                onClick={setUiState({ catalogFilter: "saved" })}
              >
                Saved Rooms
              </cf-button>
              <cf-button
                size="sm"
                color={uiState("catalogFilter", "saved") === "archived"
                  ? "primary"
                  : "neutral"}
                variant={uiState("catalogFilter", "saved") === "archived"
                  ? "solid"
                  : "outline"}
                onClick={setUiState({ catalogFilter: "archived" })}
              >
                Archived Rooms
              </cf-button>
            </cf-hstack>

            <cf-vstack gap="2">
              <cf-each
                view={visibleRoomsView}
                params={{ catalogFilter: uiState("catalogFilter", "saved") }}
                key="roomId"
                empty={<p className="cf-muted">No rooms available.</p>}
              >
                {(r: ViewRow<typeof visibleRoomsView>) => (
                  <cf-card>
                    <cf-hstack justify="between" align="center" gap="3">
                      <cf-hstack gap="2" align="center">
                        <strong>
                          {(r.kind === "direct" ? "👤 " : "# ") + r.title}
                        </strong>
                        {r.requiresTeamOnly && (
                          <cf-badge variant="outline" color="primary" size="xs">
                            TeamEng
                          </cf-badge>
                        )}
                      </cf-hstack>
                      <cf-button
                        size="sm"
                        color={uiState("catalogFilter", "saved") === "archived"
                          ? "neutral"
                          : "danger"}
                        variant="outline"
                        onClick={setCatalogState({
                          roomId: r.roomId,
                          state:
                            uiState("catalogFilter", "saved") === "archived"
                              ? "saved"
                              : "archived",
                        })}
                      >
                        {uiState("catalogFilter", "saved") === "archived"
                          ? "Unarchive"
                          : "Archive"}
                      </cf-button>
                    </cf-hstack>
                  </cf-card>
                )}
              </cf-each>
            </cf-vstack>

            <section
              data-ui-pattern={CHAT_START_SURFACE}
              data-ui-event-integrity={CHAT_START_SURFACE}
              data-ui-action={CHAT_START_ACTION}
            >
              <cf-hstack gap="2" align="center">
                <cf-input
                  placeholder="New group room title..."
                  value={uiState("newRoomTitle", "")}
                  oncf-input={bindUiState("newRoomTitle")}
                />
                <cf-button
                  color="primary"
                  variant="solid"
                  size="md"
                  onClick={createRoom(
                    {
                      title: uiState("newRoomTitle", ""),
                      joinable: true,
                      requiresTeamOnly: false,
                      ownersMayObliterate: true,
                    },
                    { clearUiState: ["newRoomTitle"] },
                  )}
                >
                  New Group Chat
                </cf-button>
              </cf-hstack>
            </section>
          </cf-vstack>
        </div>
      </cf-theme>
    ),
    createRoom,
    openDirectRoom,
    joinJoinableRoom,
    setCatalogState,
    visibleRoomsView,
    activeRoomsWindow,
    userCatalogView,
  };
});
