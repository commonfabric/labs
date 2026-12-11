/**
 * Self-contained Common Fabric `FabriChat` multi-room messaging pattern module
 * compiled ahead-of-time via `compilePatternSource()` into a `PlanBundle`
 * enforcing all 8 `<TrustedSurface>` gesture bindings, per-room `OWNER` /
 * `WRITE` / `READ` access control, CFC `team-eng` clearance, `authored-by`
 * message and reaction ownership, flat threads, single-emoji `.wasm`
 * validation, `#profile` face joins, and isolated `.uhot` `UserCatalog`s.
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
  defineStatement,
  defineView,
  defineWishRelation,
  i64ToUtf8,
  isNull,
  mintCap,
  NAME,
  pattern,
  regexExtractAll,
  regexMatch,
  scan,
  setUiState,
  strCodepointSlice,
  strGraphemeCount,
  strReplaceAll,
  strToLower,
  strTrim,
  UI,
  uiState,
  wish,
} from "../src/stdlib/pattern-dsl.ts";

/** Trusted surface identifier for message composition. */
export const CHAT_SEND_SURFACE = "ChatSendSurface";

/** Trusted action identifier for sending a message. */
export const CHAT_SEND_ACTION = "ChatSend";

/** Trusted surface identifier for inline message editing. */
export const CHAT_EDIT_SURFACE = "ChatEditSurface";

/** Trusted action identifier for saving an edited message. */
export const CHAT_EDIT_ACTION = "ChatEdit";

/** Trusted surface identifier for author message soft-deletion. */
export const CHAT_DELETE_SURFACE = "ChatDeleteSurface";

/** Trusted action identifier for soft-deleting a message. */
export const CHAT_DELETE_ACTION = "ChatDelete";

/** Trusted surface identifier for message obliteration. */
export const CHAT_OBLITERATE_SURFACE = "ChatObliterateSurface";

/** Trusted action identifier for obliterating a message. */
export const CHAT_OBLITERATE_ACTION = "ChatObliterate";

/** Trusted surface identifier for emoji reactions. */
export const CHAT_REACT_SURFACE = "ChatReactSurface";

/** Trusted action identifier for adding or toggling an emoji reaction. */
export const CHAT_REACT_ACTION = "ChatReact";

/** Trusted action identifier for retracting an emoji reaction. */
export const CHAT_UNREACT_ACTION = "ChatUnreact";

/** Trusted surface identifier for creating group or direct rooms. */
export const CHAT_START_SURFACE = "ChatStartSurface";

/** Trusted action identifier for starting a room. */
export const CHAT_START_ACTION = "ChatStart";

/** Trusted surface identifier for adding a member to a group room. */
export const CHAT_ADD_MEMBER_SURFACE = "ChatAddMemberSurface";

/** Trusted action identifier for adding a room member. */
export const CHAT_ADD_MEMBER_ACTION = "ChatAddMember";

/** Trusted surface identifier for renaming a room or thread. */
export const CHAT_RETITLE_SURFACE = "ChatRetitleSurface";

/** Trusted action identifier for renaming a room or thread. */
export const CHAT_RETITLE_ACTION = "ChatRetitle";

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
const MSG_SEQ_KEY = "msg_seq";
const RX_SEQ_KEY = "rx_seq";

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

const TeamChatCounters = defineRelation("teamChatCounters", {
  relationId: 29,
  primaryKey: "counterKey",
  skipPolicy: "audited",
  sharedPartitionMaxExistenceConfId: TEAM_CONF,
  declaredConfId: TEAM_CONF,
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

/** Isolated `owner-private` per-user `.uhot` room catalog relation. */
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

/** Room and thread `Messages` relation stamped `authored-by` caller. */
export const Messages = defineRelation("messages", {
  relationId: 24,
  primaryKey: "msgId",
  skipPolicy: "audited",
  sharedPartitionMaxExistenceConfId: TEAM_CONF,
  writeAuthorizedPrincipals: ["*"],
  stampAuthoredByCaller: true,
  columns: {
    msgId: "utf8",
    roomId: "utf8",
    roomCap: "cap_read",
    msgCap: "cap_read",
    authorDid: "utf8",
    authorName: "utf8",
    body: "utf8",
    isDeleted: "bool",
    isObliterated: "bool",
    sentAtIso: "utf8",
    sentAtNsec: "i64",
    editedAtNsec: "i64",
    quotesMsgId: "utf8",
    threadRootId: "utf8",
    shownIn: "utf8",
    topicMentions: "utf8",
  },
});

/** Explicit thread title metadata keyed by `roomId + ":" + threadRootId`. */
export const ThreadMeta = defineRelation("threadMeta", {
  relationId: 25,
  primaryKey: "threadKey",
  skipPolicy: "audited",
  sharedPartitionMaxExistenceConfId: TEAM_CONF,
  writeAuthorizedPrincipals: ["*"],
  stampAuthoredByCaller: true,
  columns: {
    threadKey: "utf8",
    roomId: "utf8",
    threadRootId: "utf8",
    title: "utf8",
    updatedByDid: "utf8",
    updatedAtIso: "utf8",
  },
});

/** Target-anchor relation indexing reacted message capability handles. */
export const ReactionTargets = defineRelation("reactionTargets", {
  relationId: 27,
  primaryKey: "msgId",
  skipPolicy: "audited",
  sharedPartitionMaxExistenceConfId: TEAM_CONF,
  writeAuthorizedPrincipals: ["*"],
  columns: {
    msgId: "utf8",
    msgCap: "cap_read",
  },
});

/** Audited stand-off `Reactions` statement table stamped `authored-by`. */
export const Reactions = defineStatement("reactions", {
  relationId: 26,
  primaryKey: "reactionId",
  skipPolicy: "audited",
  sharedPartitionMaxExistenceConfId: TEAM_CONF,
  writeAuthorizedPrincipals: ["*"],
  stampAuthoredByCaller: true,
  statementKeyColumns: {
    subject: "subjectCap",
    target: "targetCap",
    issuer: "issuerDid",
    id: "reactionId",
    payload: "payload",
  },
  columns: {
    reactionId: "utf8",
    subjectCap: "cap_read",
    targetCap: "cap_read",
    roomId: "utf8",
    targetMsgId: "utf8",
    emoji: "utf8",
    issuerDid: "utf8",
    sentAtNsec: "i64",
    payload: "utf8",
  },
});

/**
 * Helper for public room, message, and reaction handlers, which increments and
 * returns the monotonic sequence counter stored at `counterKey`.
 */
function allocChatCounter(counterKey: string): number {
  let nextValue = 1;
  if (ChatCounters.has(counterKey)) {
    nextValue = ChatCounters.get(counterKey).nextValue + 1;
  }
  ChatCounters.set(counterKey, { counterKey, nextValue }, 0);
  return nextValue;
}

/**
 * Helper for `team-eng` room handlers, which increments and returns the
 * confidential sequence counter stored at `counterKey` without mutating public
 * `ChatCounters`.
 */
function allocTeamChatCounter(counterKey: string): number {
  let nextValue = 1;
  if (TeamChatCounters.has(counterKey)) {
    nextValue = TeamChatCounters.get(counterKey).nextValue + 1;
  }
  TeamChatCounters.set(counterKey, { counterKey, nextValue }, TEAM_CONF);
  return nextValue;
}

/**
 * Helper for handlers and views, which computes `actorDid`'s effective room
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

/**
 * Helper for room write handlers, which asserts that `roomId` exists and that
 * `actorDid` holds `"OWNER"` or `"WRITE"` access.
 */
function requireWriteAccess(roomId: string, actorDid: string): string {
  assert(Rooms.has(roomId), "ROOM_NOT_FOUND", "Room not found");
  const room = Rooms.get(roomId);
  if (room.requiresTeamOnly) {
    assert(
      callerHasClearance(TEAM_CONF),
      "CFC_CLEARANCE_DENIED",
      "Room requires team clearance",
    );
  }
  const level = effectiveAccessLevel(roomId, actorDid);
  assert(
    level === "OWNER" || level === "WRITE",
    "WRITE_ACCESS_DENIED",
    "Write access to this room is required",
  );
  return level;
}

/**
 * Helper for reaction handlers, which trims `emoji` and verifies it is a single
 * extended-pictographic Unicode grapheme cluster inside `.wasm`.
 */
function validateSingleEmoji(emoji: string): string {
  const clean = strTrim(emoji);
  assert(
    strGraphemeCount(clean) === 1 &&
      regexMatch(clean, "^\\p{Extended_Pictographic}"),
    "INVALID_REACTION_EMOJI",
    "Reaction must be a single emoji",
  );
  return clean;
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
    const seq = allocChatCounter(ROOM_SEQ_KEY);
    const createdNsec = nowNsec + seq;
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
    const seq = allocChatCounter(ROOM_SEQ_KEY);
    const createdNsec = nowNsec + seq;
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

/** Adds a member to a group room after verifying `OWNER` access in `.wasm`. */
export const addMember = defineHandler(
  "addMember",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "nowIso", kind: "utf8", systemBinding: "nowIso" },
      { name: "roomId", kind: "utf8" },
      { name: "targetDid", kind: "utf8" },
      { name: "accessLevel", kind: "utf8", optional: true },
    ],
    returnType: "utf8",
    trustedSurface: {
      surfaceId: CHAT_ADD_MEMBER_SURFACE,
      actionId: CHAT_ADD_MEMBER_ACTION,
    },
  },
  ({ callerDid, nowIso, roomId, targetDid, accessLevel }) => {
    const cleanRoomId = strTrim(roomId);
    const cleanTarget = strTrim(targetDid);
    assert(cleanTarget.length > 0, "EMPTY_MEMBER_DID", "Member DID required");
    assert(Rooms.has(cleanRoomId), "ROOM_NOT_FOUND", "Room not found");

    const callerMemberKey = cleanRoomId + ":" + callerDid;
    assert(
      RoomMembers.has(callerMemberKey) &&
        RoomMembers.get(callerMemberKey).accessLevel === "OWNER",
      "OWNER_REQUIRED",
      "Only a room OWNER may add members",
    );

    const room = Rooms.get(cleanRoomId);
    if (room.requiresTeamOnly) {
      assert(
        callerHasClearance(TEAM_CONF),
        "CFC_CLEARANCE_DENIED",
        "Room requires team clearance",
      );
    }
    assert(
      room.kind !== "direct",
      "DIRECT_FIXED_PAIR",
      "Direct chats have a fixed pair of participants",
    );

    const rawLevel = isNull(accessLevel) || strTrim(accessLevel).length === 0
      ? "WRITE"
      : strTrim(accessLevel);
    assert(
      rawLevel === "OWNER" || rawLevel === "WRITE" || rawLevel === "READ",
      "INVALID_ACCESS_LEVEL",
      "Access level must be OWNER, WRITE, or READ",
    );

    const memberKey = cleanRoomId + ":" + cleanTarget;
    const prevCatalog = RoomMembers.has(memberKey)
      ? RoomMembers.get(memberKey).catalogState
      : "saved";

    if (room.requiresTeamOnly) {
      RoomMembers.set(
        memberKey,
        {
          memberKey,
          roomId: cleanRoomId,
          memberDid: cleanTarget,
          accessLevel: rawLevel,
          joinedAt: nowIso,
          catalogState: prevCatalog,
        },
        TEAM_CONF,
      );
    } else {
      RoomMembers.set(
        memberKey,
        {
          memberKey,
          roomId: cleanRoomId,
          memberDid: cleanTarget,
          accessLevel: rawLevel,
          joinedAt: nowIso,
          catalogState: prevCatalog,
        },
        0,
      );
    }
    return memberKey;
  },
);

/** Updates or revokes a principal's `RoomMembers` role after `OWNER` check. */
export const configureRoomAccess = defineHandler(
  "configureRoomAccess",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "nowIso", kind: "utf8", systemBinding: "nowIso" },
      { name: "roomId", kind: "utf8" },
      { name: "targetDid", kind: "utf8" },
      { name: "accessLevel", kind: "utf8" },
    ],
    returnType: "utf8",
  },
  ({ callerDid, nowIso, roomId, targetDid, accessLevel }) => {
    const cleanRoomId = strTrim(roomId);
    const cleanTarget = strTrim(targetDid);
    const cleanLevel = strTrim(accessLevel);
    assert(Rooms.has(cleanRoomId), "ROOM_NOT_FOUND", "Room not found");

    const callerMemberKey = cleanRoomId + ":" + callerDid;
    assert(
      RoomMembers.has(callerMemberKey) &&
        RoomMembers.get(callerMemberKey).accessLevel === "OWNER",
      "OWNER_REQUIRED",
      "Only a room OWNER may configure room access",
    );

    const room = Rooms.get(cleanRoomId);
    if (room.requiresTeamOnly) {
      assert(
        callerHasClearance(TEAM_CONF),
        "CFC_CLEARANCE_DENIED",
        "Room requires team clearance",
      );
    }
    assert(
      room.kind !== "direct",
      "DIRECT_FIXED_PAIR",
      "Direct chats have a fixed pair of participants",
    );
    assert(
      cleanLevel === "OWNER" ||
        cleanLevel === "WRITE" ||
        cleanLevel === "READ" ||
        cleanLevel === "REVOKED" ||
        cleanLevel === "NONE",
      "INVALID_ACCESS_LEVEL",
      "Access level must be OWNER, WRITE, READ, REVOKED, or NONE",
    );

    const storedLevel = cleanLevel === "NONE" ? "REVOKED" : cleanLevel;
    const memberKey = cleanRoomId + ":" + cleanTarget;
    const prevCatalog = RoomMembers.has(memberKey)
      ? RoomMembers.get(memberKey).catalogState
      : "saved";

    if (room.requiresTeamOnly) {
      RoomMembers.set(
        memberKey,
        {
          memberKey,
          roomId: cleanRoomId,
          memberDid: cleanTarget,
          accessLevel: storedLevel,
          joinedAt: nowIso,
          catalogState: prevCatalog,
        },
        TEAM_CONF,
      );
    } else {
      RoomMembers.set(
        memberKey,
        {
          memberKey,
          roomId: cleanRoomId,
          memberDid: cleanTarget,
          accessLevel: storedLevel,
          joinedAt: nowIso,
          catalogState: prevCatalog,
        },
        0,
      );
    }
    return storedLevel;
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

/** Renames a room (`ChatRetitleSurface` / `ChatRetitle`) inside `.wasm`. */
export const retitleRoom = defineHandler(
  "retitleRoom",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "roomId", kind: "utf8" },
      { name: "title", kind: "utf8" },
    ],
    returnType: "utf8",
    trustedSurface: {
      surfaceId: CHAT_RETITLE_SURFACE,
      actionId: CHAT_RETITLE_ACTION,
    },
  },
  ({ callerDid, roomId, title }) => {
    const cleanRoomId = strTrim(roomId);
    const cleanTitle = strTrim(title);
    assert(
      cleanTitle.length > 0,
      "EMPTY_ROOM_TITLE",
      "Room title cannot be empty",
    );
    requireWriteAccess(cleanRoomId, callerDid);

    const room = Rooms.get(cleanRoomId);
    if (room.requiresTeamOnly) {
      Rooms.set(
        cleanRoomId,
        {
          ...room,
          title: cleanTitle,
        },
        TEAM_CONF,
      );
    } else {
      Rooms.set(
        cleanRoomId,
        {
          ...room,
          title: cleanTitle,
        },
        0,
      );
    }

    const catalogKey = callerDid + ":" + cleanRoomId;
    const prevState = UserCatalog.has(catalogKey)
      ? UserCatalog.get(catalogKey).state
      : "saved";
    if (room.requiresTeamOnly) {
      UserCatalog.set(
        catalogKey,
        {
          catalogKey,
          ownerDid: callerDid,
          roomId: cleanRoomId,
          roomCap: room.roomCap,
          state: prevState,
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
          roomId: cleanRoomId,
          roomCap: room.roomCap,
          state: prevState,
          lastTitle: cleanTitle,
        },
        OWNER_PRIVATE_CONF,
      );
    }
    return cleanTitle;
  },
);

/** Renames a flat thread root (`ChatRetitleSurface` / `ChatRetitle`). */
export const retitleThread = defineHandler(
  "retitleThread",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "nowIso", kind: "utf8", systemBinding: "nowIso" },
      { name: "roomId", kind: "utf8" },
      { name: "threadRootId", kind: "utf8" },
      { name: "title", kind: "utf8" },
    ],
    returnType: "utf8",
    trustedSurface: {
      surfaceId: CHAT_RETITLE_SURFACE,
      actionId: CHAT_RETITLE_ACTION,
    },
  },
  ({ callerDid, nowIso, roomId, threadRootId, title }) => {
    const cleanRoomId = strTrim(roomId);
    const cleanRootId = strTrim(threadRootId);
    const cleanTitle = strTrim(title);
    assert(
      cleanTitle.length > 0,
      "EMPTY_THREAD_TITLE",
      "Thread title cannot be empty",
    );
    requireWriteAccess(cleanRoomId, callerDid);

    assert(
      Messages.has(cleanRootId),
      "ROOT_NOT_FOUND",
      "Thread root message not found",
    );
    const rootMsg = Messages.get(cleanRootId);
    assert(
      rootMsg.roomId === cleanRoomId,
      "ROOT_WRONG_ROOM",
      "Thread root belongs to a different room",
    );
    assert(
      rootMsg.threadRootId.length === 0,
      "NESTED_THREAD_FORBIDDEN",
      "Nested threads are not permitted",
    );

    const room = Rooms.get(cleanRoomId);
    const threadKey = cleanRoomId + ":" + cleanRootId;
    if (room.requiresTeamOnly) {
      ThreadMeta.set(
        threadKey,
        {
          threadKey,
          roomId: cleanRoomId,
          threadRootId: cleanRootId,
          title: cleanTitle,
          updatedByDid: callerDid,
          updatedAtIso: nowIso,
        },
        TEAM_CONF,
      );
    } else {
      ThreadMeta.set(
        threadKey,
        {
          threadKey,
          roomId: cleanRoomId,
          threadRootId: cleanRootId,
          title: cleanTitle,
          updatedByDid: callerDid,
          updatedAtIso: nowIso,
        },
        0,
      );
    }
    return cleanTitle;
  },
);

/** Sends a main-stream or flat-thread message (`ChatSendSurface` / `ChatSend`). */
export const sendMessage = defineHandler(
  "sendMessage",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "spaceDid", kind: "utf8", systemBinding: "spaceDid" },
      { name: "nowNsec", kind: "i64", systemBinding: "nowNsec" },
      { name: "nowIso", kind: "utf8", systemBinding: "nowIso" },
      { name: "roomId", kind: "utf8" },
      { name: "body", kind: "utf8" },
      { name: "quotesMsgId", kind: "utf8", optional: true },
      { name: "threadRootId", kind: "utf8", optional: true },
      { name: "alsoToMain", kind: "bool", optional: true },
      { name: "threadTitle", kind: "utf8", optional: true },
      { name: "messageId", kind: "utf8", optional: true },
    ],
    returnType: "utf8",
    maxFuel: 45_000,
    trustedSurface: {
      surfaceId: CHAT_SEND_SURFACE,
      actionId: CHAT_SEND_ACTION,
    },
  },
  ({
    callerDid,
    spaceDid,
    nowNsec,
    nowIso,
    roomId,
    body,
    quotesMsgId,
    threadRootId,
    alsoToMain,
    threadTitle,
    messageId,
  }) => {
    const cleanRoomId = strTrim(roomId);
    const cleanBody = strTrim(body);
    assert(
      cleanBody.length > 0,
      "EMPTY_MESSAGE",
      "Message body cannot be empty",
    );
    requireWriteAccess(cleanRoomId, callerDid);

    const room = Rooms.get(cleanRoomId);
    const cleanRootId = isNull(threadRootId) ? "" : strTrim(threadRootId);
    const cleanQuoteId = isNull(quotesMsgId) ? "" : strTrim(quotesMsgId);

    if (cleanRootId.length > 0) {
      assert(
        Messages.has(cleanRootId),
        "ROOT_NOT_FOUND",
        "Thread root message not found",
      );
      const parentRow = Messages.get(cleanRootId);
      assert(
        parentRow.roomId === cleanRoomId,
        "ROOT_WRONG_ROOM",
        "Thread root belongs to a different room",
      );
      assert(
        parentRow.threadRootId.length === 0,
        "NESTED_THREAD_FORBIDDEN",
        "Nested threads are not permitted",
      );
    }

    if (cleanQuoteId.length > 0) {
      assert(
        Messages.has(cleanQuoteId),
        "QUOTE_NOT_FOUND",
        "Quoted message not found",
      );
      const quoteRow = Messages.get(cleanQuoteId);
      assert(
        quoteRow.roomId === cleanRoomId,
        "QUOTE_WRONG_ROOM",
        "Quoted message belongs to a different room",
      );
      if (cleanRootId.length > 0) {
        assert(
          cleanQuoteId === cleanRootId || quoteRow.threadRootId === cleanRootId,
          "QUOTE_OUTSIDE_THREAD",
          "Thread replies may only quote messages in the same thread",
        );
      } else {
        assert(
          quoteRow.shownIn !== "thread",
          "QUOTE_THREAD_ONLY_IN_MAIN",
          "Main stream messages cannot quote thread-only replies",
        );
      }
    }

    if (!isNull(threadTitle) && strTrim(threadTitle).length > 0) {
      assert(
        cleanRootId.length > 0,
        "THREAD_TITLE_WITHOUT_THREAD",
        "Only a thread reply can initialize a thread title",
      );
      const cleanThreadTitle = strTrim(threadTitle);
      const threadKey = cleanRoomId + ":" + cleanRootId;
      assert(
        !ThreadMeta.has(threadKey),
        "THREAD_ALREADY_TITLED",
        "Thread already has an explicit title; use retitleThread instead",
      );
      if (room.requiresTeamOnly) {
        ThreadMeta.set(
          threadKey,
          {
            threadKey,
            roomId: cleanRoomId,
            threadRootId: cleanRootId,
            title: cleanThreadTitle,
            updatedByDid: callerDid,
            updatedAtIso: nowIso,
          },
          TEAM_CONF,
        );
      } else {
        ThreadMeta.set(
          threadKey,
          {
            threadKey,
            roomId: cleanRoomId,
            threadRootId: cleanRootId,
            title: cleanThreadTitle,
            updatedByDid: callerDid,
            updatedAtIso: nowIso,
          },
          0,
        );
      }
    }

    const msgCap = mintCap(spaceDid, "msg", "read");
    const resolvedMsgId = !isNull(messageId) && strTrim(messageId).length > 0
      ? strTrim(messageId)
      : capHandleId(msgCap);
    assert(
      !Messages.has(resolvedMsgId),
      "DUPLICATE_MESSAGE_ID",
      "Message ID already exists",
    );

    const authorName = WishedProfiles.has(callerDid) &&
        strTrim(WishedProfiles.get(callerDid).name).length > 0
      ? WishedProfiles.get(callerDid).name
      : callerDid;
    const broadcastToMain = !isNull(alsoToMain) && alsoToMain;
    const shownIn = cleanRootId.length > 0
      ? (broadcastToMain ? "both" : "thread")
      : "main";
    const seq = room.requiresTeamOnly
      ? allocTeamChatCounter(MSG_SEQ_KEY)
      : allocChatCounter(MSG_SEQ_KEY);
    const sentAtNsec = nowNsec + seq;
    const topicMentions = regexExtractAll(cleanBody, "top/[1-9][0-9]*");

    if (room.requiresTeamOnly) {
      ReactionTargets.set(
        resolvedMsgId,
        {
          msgId: resolvedMsgId,
          msgCap,
        },
        TEAM_CONF,
      );
      Messages.set(
        resolvedMsgId,
        {
          msgId: resolvedMsgId,
          roomId: cleanRoomId,
          roomCap: room.roomCap,
          msgCap,
          authorDid: callerDid,
          authorName,
          body: cleanBody,
          isDeleted: false,
          isObliterated: false,
          sentAtIso: nowIso,
          sentAtNsec,
          editedAtNsec: 0,
          quotesMsgId: cleanQuoteId,
          threadRootId: cleanRootId,
          shownIn,
          topicMentions,
        },
        TEAM_CONF,
      );
    } else {
      ReactionTargets.set(
        resolvedMsgId,
        {
          msgId: resolvedMsgId,
          msgCap,
        },
        0,
      );
      Messages.set(
        resolvedMsgId,
        {
          msgId: resolvedMsgId,
          roomId: cleanRoomId,
          roomCap: room.roomCap,
          msgCap,
          authorDid: callerDid,
          authorName,
          body: cleanBody,
          isDeleted: false,
          isObliterated: false,
          sentAtIso: nowIso,
          sentAtNsec,
          editedAtNsec: 0,
          quotesMsgId: cleanQuoteId,
          threadRootId: cleanRootId,
          shownIn,
          topicMentions,
        },
        0,
      );
    }
    return resolvedMsgId;
  },
);

/** Edits a live message (`ChatEditSurface` / `ChatEdit`) under `authored-by`. */
export const editMessage = defineHandler(
  "editMessage",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "nowNsec", kind: "i64", systemBinding: "nowNsec" },
      { name: "roomId", kind: "utf8" },
      { name: "messageId", kind: "utf8" },
      { name: "newBody", kind: "utf8" },
    ],
    returnType: "utf8",
    maxFuel: 35_000,
    trustedSurface: {
      surfaceId: CHAT_EDIT_SURFACE,
      actionId: CHAT_EDIT_ACTION,
    },
    authoredByTupleChecks: [{ relation: Messages, keyParam: "messageId" }],
  },
  ({ callerDid, nowNsec, roomId, messageId, newBody }) => {
    const cleanRoomId = strTrim(roomId);
    const cleanMsgId = strTrim(messageId);
    const cleanBody = strTrim(newBody);
    assert(
      cleanBody.length > 0,
      "EMPTY_MESSAGE",
      "Edited message body cannot be empty",
    );
    requireWriteAccess(cleanRoomId, callerDid);

    assert(Messages.has(cleanMsgId), "MSG_NOT_FOUND", "Message not found");
    const msg = Messages.get(cleanMsgId);
    assert(
      msg.roomId === cleanRoomId,
      "MSG_WRONG_ROOM",
      "Message belongs to a different room",
    );
    assert(
      !msg.isDeleted && !msg.isObliterated,
      "MSG_DELETED",
      "Cannot edit a deleted or obliterated message",
    );
    assert(
      Messages.authorOf(cleanMsgId) === callerDid &&
        msg.authorDid === callerDid,
      "AUTHOR_REQUIRED",
      "Only the message author may edit a message",
    );

    const room = Rooms.get(cleanRoomId);
    const editedAtNsec = nowNsec +
      (room.requiresTeamOnly
        ? allocTeamChatCounter(MSG_SEQ_KEY)
        : allocChatCounter(MSG_SEQ_KEY));
    const topicMentions = regexExtractAll(cleanBody, "top/[1-9][0-9]*");

    if (room.requiresTeamOnly) {
      Messages.set(
        cleanMsgId,
        {
          ...msg,
          body: cleanBody,
          editedAtNsec,
          topicMentions,
        },
        TEAM_CONF,
      );
    } else {
      Messages.set(
        cleanMsgId,
        {
          ...msg,
          body: cleanBody,
          editedAtNsec,
          topicMentions,
        },
        0,
      );
    }
    return cleanMsgId;
  },
);

/** Soft-deletes a live message (`ChatDeleteSurface` / `ChatDelete`). */
export const deleteMessage = defineHandler(
  "deleteMessage",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "nowNsec", kind: "i64", systemBinding: "nowNsec" },
      { name: "roomId", kind: "utf8" },
      { name: "messageId", kind: "utf8" },
    ],
    returnType: "utf8",
    maxFuel: 35_000,
    trustedSurface: {
      surfaceId: CHAT_DELETE_SURFACE,
      actionId: CHAT_DELETE_ACTION,
    },
    authoredByTupleChecks: [{ relation: Messages, keyParam: "messageId" }],
  },
  ({ callerDid, nowNsec, roomId, messageId }) => {
    const cleanRoomId = strTrim(roomId);
    const cleanMsgId = strTrim(messageId);
    requireWriteAccess(cleanRoomId, callerDid);

    assert(Messages.has(cleanMsgId), "MSG_NOT_FOUND", "Message not found");
    const msg = Messages.get(cleanMsgId);
    assert(
      msg.roomId === cleanRoomId,
      "MSG_WRONG_ROOM",
      "Message belongs to a different room",
    );
    assert(
      !msg.isDeleted && !msg.isObliterated,
      "MSG_DELETED",
      "Message was already deleted",
    );
    assert(
      Messages.authorOf(cleanMsgId) === callerDid &&
        msg.authorDid === callerDid,
      "AUTHOR_REQUIRED",
      "Only the message author may delete a message",
    );

    const room = Rooms.get(cleanRoomId);
    const editedAtNsec = nowNsec +
      (room.requiresTeamOnly
        ? allocTeamChatCounter(MSG_SEQ_KEY)
        : allocChatCounter(MSG_SEQ_KEY));

    if (room.requiresTeamOnly) {
      Messages.set(
        cleanMsgId,
        {
          ...msg,
          body: "",
          isDeleted: true,
          editedAtNsec,
          topicMentions: "",
        },
        TEAM_CONF,
      );
    } else {
      Messages.set(
        cleanMsgId,
        {
          ...msg,
          body: "",
          isDeleted: true,
          editedAtNsec,
          topicMentions: "",
        },
        0,
      );
    }
    return cleanMsgId;
  },
);

/**
 * Obliterates a message (`ChatObliterateSurface` / `ChatObliterate`): in 1:1
 * DMs only the author may obliterate; in group rooms only an `OWNER` may
 * obliterate when `ownersMayObliterate` is enabled.
 */
export const obliterateMessage = defineHandler(
  "obliterateMessage",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "nowNsec", kind: "i64", systemBinding: "nowNsec" },
      { name: "roomId", kind: "utf8" },
      { name: "messageId", kind: "utf8" },
    ],
    returnType: "utf8",
    maxFuel: 35_000,
    trustedSurface: {
      surfaceId: CHAT_OBLITERATE_SURFACE,
      actionId: CHAT_OBLITERATE_ACTION,
    },
  },
  ({ callerDid, nowNsec, roomId, messageId }) => {
    const cleanRoomId = strTrim(roomId);
    const cleanMsgId = strTrim(messageId);
    requireWriteAccess(cleanRoomId, callerDid);

    const room = Rooms.get(cleanRoomId);
    assert(Messages.has(cleanMsgId), "MSG_NOT_FOUND", "Message not found");
    const msg = Messages.get(cleanMsgId);
    assert(
      msg.roomId === cleanRoomId,
      "MSG_WRONG_ROOM",
      "Message belongs to a different room",
    );
    assert(
      !msg.isObliterated,
      "ALREADY_OBLITERATED",
      "Message was already obliterated",
    );

    if (room.kind === "direct") {
      assert(
        Messages.authorOf(cleanMsgId) === callerDid &&
          msg.authorDid === callerDid,
        "DIRECT_OBLITERATE_AUTHOR_ONLY",
        "Only the author may obliterate a message in a 1:1 direct chat",
      );
    } else {
      const callerMemberKey = cleanRoomId + ":" + callerDid;
      assert(
        RoomMembers.has(callerMemberKey) &&
          RoomMembers.get(callerMemberKey).accessLevel === "OWNER" &&
          room.ownersMayObliterate,
        "GROUP_OBLITERATE_OWNER_ONLY",
        "Only a group room OWNER may obliterate a message",
      );
    }

    const editedAtNsec = nowNsec +
      (room.requiresTeamOnly
        ? allocTeamChatCounter(MSG_SEQ_KEY)
        : allocChatCounter(MSG_SEQ_KEY));
    if (room.requiresTeamOnly) {
      Messages.set(
        cleanMsgId,
        {
          ...msg,
          authorName: "",
          body: "",
          isDeleted: true,
          isObliterated: true,
          editedAtNsec,
          topicMentions: "",
        },
        TEAM_CONF,
      );
    } else {
      Messages.set(
        cleanMsgId,
        {
          ...msg,
          authorName: "",
          body: "",
          isDeleted: true,
          isObliterated: true,
          editedAtNsec,
          topicMentions: "",
        },
        0,
      );
    }
    return cleanMsgId;
  },
);

/** Toggles a single-emoji stand-off reaction (`ChatReactSurface` / `ChatReact`). */
export const toggleReaction = defineHandler(
  "toggleReaction",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "spaceDid", kind: "utf8", systemBinding: "spaceDid" },
      { name: "nowNsec", kind: "i64", systemBinding: "nowNsec" },
      { name: "roomId", kind: "utf8" },
      { name: "messageId", kind: "utf8" },
      { name: "emoji", kind: "utf8" },
    ],
    returnType: "utf8",
    maxFuel: 35_000,
    trustedSurface: {
      surfaceId: CHAT_REACT_SURFACE,
      actionId: CHAT_REACT_ACTION,
    },
  },
  ({ callerDid, spaceDid, nowNsec, roomId, messageId, emoji }) => {
    const cleanRoomId = strTrim(roomId);
    const cleanMsgId = strTrim(messageId);
    const cleanEmoji = validateSingleEmoji(emoji);
    requireWriteAccess(cleanRoomId, callerDid);

    const room = Rooms.get(cleanRoomId);
    assert(Messages.has(cleanMsgId), "MSG_NOT_FOUND", "Message not found");
    const msg = Messages.get(cleanMsgId);
    assert(
      msg.roomId === cleanRoomId,
      "MSG_WRONG_ROOM",
      "Message belongs to a different room",
    );
    assert(
      !msg.isDeleted && !msg.isObliterated,
      "MSG_DELETED",
      "Cannot react to a deleted or obliterated message",
    );

    const reactionId = "rx:" +
      cleanRoomId +
      ":" +
      cleanMsgId +
      ":" +
      callerDid +
      ":" +
      cleanEmoji;

    let result = reactionId;
    if (Reactions.has(reactionId)) {
      const existing = Reactions.get(reactionId);
      assert(
        existing.issuerDid === callerDid,
        "REACTION_AUTHOR_ONLY",
        "Only the reaction issuer may remove this reaction",
      );
      if (room.requiresTeamOnly) {
        Reactions.delete(reactionId, TEAM_CONF);
      } else {
        Reactions.delete(reactionId, 0);
      }
      result = "removed";
    } else {
      const reactionCap = mintCap(spaceDid, "reaction", "read");
      const sentAtNsec = nowNsec +
        (room.requiresTeamOnly
          ? allocTeamChatCounter(RX_SEQ_KEY)
          : allocChatCounter(RX_SEQ_KEY));
      const payload = cleanEmoji + ":" + callerDid + ":" +
        i64ToUtf8(sentAtNsec);

      if (room.requiresTeamOnly) {
        ReactionTargets.set(
          cleanMsgId,
          {
            msgId: cleanMsgId,
            msgCap: msg.msgCap,
          },
          TEAM_CONF,
        );
        Reactions.set(
          reactionId,
          {
            reactionId,
            subjectCap: reactionCap,
            targetCap: msg.msgCap,
            roomId: cleanRoomId,
            targetMsgId: cleanMsgId,
            emoji: cleanEmoji,
            issuerDid: callerDid,
            sentAtNsec,
            payload,
          },
          TEAM_CONF,
        );
      } else {
        ReactionTargets.set(
          cleanMsgId,
          {
            msgId: cleanMsgId,
            msgCap: msg.msgCap,
          },
          0,
        );
        Reactions.set(
          reactionId,
          {
            reactionId,
            subjectCap: reactionCap,
            targetCap: msg.msgCap,
            roomId: cleanRoomId,
            targetMsgId: cleanMsgId,
            emoji: cleanEmoji,
            issuerDid: callerDid,
            sentAtNsec,
            payload,
          },
          0,
        );
      }
    }
    return result;
  },
);

/** Adds a single-emoji stand-off reaction (`ChatReactSurface` / `ChatReact`). */
export const reactMessage = defineHandler(
  "reactMessage",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "spaceDid", kind: "utf8", systemBinding: "spaceDid" },
      { name: "nowNsec", kind: "i64", systemBinding: "nowNsec" },
      { name: "roomId", kind: "utf8" },
      { name: "messageId", kind: "utf8" },
      { name: "emoji", kind: "utf8" },
      { name: "reactionId", kind: "utf8", optional: true },
    ],
    returnType: "utf8",
    maxFuel: 35_000,
    trustedSurface: {
      surfaceId: CHAT_REACT_SURFACE,
      actionId: CHAT_REACT_ACTION,
    },
  },
  ({ callerDid, spaceDid, nowNsec, roomId, messageId, emoji, reactionId }) => {
    const cleanRoomId = strTrim(roomId);
    const cleanMsgId = strTrim(messageId);
    const cleanEmoji = validateSingleEmoji(emoji);
    requireWriteAccess(cleanRoomId, callerDid);

    const room = Rooms.get(cleanRoomId);
    assert(Messages.has(cleanMsgId), "MSG_NOT_FOUND", "Message not found");
    const msg = Messages.get(cleanMsgId);
    assert(
      msg.roomId === cleanRoomId,
      "MSG_WRONG_ROOM",
      "Message belongs to a different room",
    );
    assert(
      !msg.isDeleted && !msg.isObliterated,
      "MSG_DELETED",
      "Cannot react to a deleted or obliterated message",
    );

    const defaultRxId = "rx:" +
      cleanRoomId +
      ":" +
      cleanMsgId +
      ":" +
      callerDid +
      ":" +
      cleanEmoji;
    const resolvedRxId = !isNull(reactionId) && strTrim(reactionId).length > 0
      ? strTrim(reactionId)
      : defaultRxId;
    if (Reactions.has(resolvedRxId)) {
      assert(
        Reactions.get(resolvedRxId).issuerDid === callerDid,
        "DUPLICATE_REACTION_ID",
        "Reaction ID belongs to another principal",
      );
    }

    const reactionCap = mintCap(spaceDid, "reaction", "read");
    const sentAtNsec = nowNsec +
      (room.requiresTeamOnly
        ? allocTeamChatCounter(RX_SEQ_KEY)
        : allocChatCounter(RX_SEQ_KEY));
    const payload = cleanEmoji + ":" + callerDid + ":" + i64ToUtf8(sentAtNsec);

    if (room.requiresTeamOnly) {
      ReactionTargets.set(
        cleanMsgId,
        {
          msgId: cleanMsgId,
          msgCap: msg.msgCap,
        },
        TEAM_CONF,
      );
      Reactions.set(
        resolvedRxId,
        {
          reactionId: resolvedRxId,
          subjectCap: reactionCap,
          targetCap: msg.msgCap,
          roomId: cleanRoomId,
          targetMsgId: cleanMsgId,
          emoji: cleanEmoji,
          issuerDid: callerDid,
          sentAtNsec,
          payload,
        },
        TEAM_CONF,
      );
    } else {
      ReactionTargets.set(
        cleanMsgId,
        {
          msgId: cleanMsgId,
          msgCap: msg.msgCap,
        },
        0,
      );
      Reactions.set(
        resolvedRxId,
        {
          reactionId: resolvedRxId,
          subjectCap: reactionCap,
          targetCap: msg.msgCap,
          roomId: cleanRoomId,
          targetMsgId: cleanMsgId,
          emoji: cleanEmoji,
          issuerDid: callerDid,
          sentAtNsec,
          payload,
        },
        0,
      );
    }
    return resolvedRxId;
  },
);

/** Removes a stand-off reaction (`ChatReactSurface` / `ChatUnreact`). */
export const unreactMessage = defineHandler(
  "unreactMessage",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "roomId", kind: "utf8" },
      { name: "reactionId", kind: "utf8" },
    ],
    returnType: "bool",
    trustedSurface: {
      surfaceId: CHAT_REACT_SURFACE,
      actionId: CHAT_UNREACT_ACTION,
    },
    authoredByTupleChecks: [{ relation: Reactions, keyParam: "reactionId" }],
  },
  ({ callerDid, roomId, reactionId }) => {
    const cleanRoomId = strTrim(roomId);
    const cleanRxId = strTrim(reactionId);
    requireWriteAccess(cleanRoomId, callerDid);

    const room = Rooms.get(cleanRoomId);
    assert(
      Reactions.has(cleanRxId),
      "REACTION_NOT_FOUND",
      "Reaction not found",
    );
    const rx = Reactions.get(cleanRxId);
    assert(
      rx.roomId === cleanRoomId,
      "REACTION_WRONG_ROOM",
      "Reaction belongs to a different room",
    );
    assert(
      rx.issuerDid === callerDid,
      "REACTION_AUTHOR_ONLY",
      "Only the person who reacted can remove a reaction",
    );

    if (room.requiresTeamOnly) {
      Reactions.delete(cleanRxId, TEAM_CONF);
    } else {
      Reactions.delete(cleanRxId, 0);
    }
    return true;
  },
);

/**
 * Viewer-scoped visible rooms view filtering by `effectiveAccessLevel` and
 * `UserCatalog` state (`"saved"` vs `"archived"`).
 */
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
      .map((r) => {
        const accessLevel = effectiveAccessLevel(r.roomId, env.viewerDid);
        const catKey = env.viewerDid + ":" + r.roomId;
        const catalogState = UserCatalog.has(catKey)
          ? UserCatalog.get(catKey).state
          : "saved";
        return {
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
          accessLevel,
          canSend: accessLevel === "OWNER" || accessLevel === "WRITE",
          isOwner: accessLevel === "OWNER",
          catalogState,
        };
      })
      .topK("createdNsec", "desc", 50),
);

/** Selected room header metadata and viewer capability projection view. */
export const selectedRoomView = defineView(
  "selectedRoomView",
  {
    params: [
      { name: "roomId", kind: "utf8" },
      { name: "viewerDid", kind: "utf8", systemBinding: "viewerDid" },
    ],
  },
  (env) =>
    scan(Rooms)
      .filter(
        (r) =>
          r.roomId === env.roomId &&
          effectiveAccessLevel(r.roomId, env.viewerDid) !== "NONE",
      )
      .map((r) => ({
        key: r.roomId,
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
        viewerMemberKey: r.roomId + ":" + env.viewerDid,
      }))
      .leftJoin(RoomMembers, "viewerMemberKey", "memberKey", {
        rightPrefix: "mem",
      })
      .map((r) => {
        const accessLevel = effectiveAccessLevel(r.roomId, env.viewerDid);
        const isExplicitMember = r.memMemberDid.length > 0 &&
          r.memAccessLevel !== "REVOKED";
        const catKey = env.viewerDid + ":" + r.roomId;
        const catalogState = UserCatalog.has(catKey)
          ? UserCatalog.get(catKey).state
          : "saved";
        return {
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
          accessLevel,
          canSend: accessLevel === "OWNER" || accessLevel === "WRITE",
          isOwner: accessLevel === "OWNER",
          isExplicitMember,
          canJoin: r.joinable && r.kind !== "direct" && !isExplicitMember,
          catalogState,
        };
      })
      .topK("createdNsec", "desc", 1),
);

/**
 * Room participants view joined with `#profile` faces, projecting DID tail
 * `shortDidMark` (`…<last6>`) and disambiguated duplicate names.
 */
export const roomParticipantsView = defineView(
  "roomParticipantsView",
  {
    params: [{ name: "roomId", kind: "utf8" }],
  },
  (env) => {
    const dupCounts = scan(RoomMembers)
      .filter((m) => m.roomId === env.roomId && m.accessLevel !== "REVOKED")
      .map((m) => {
        const profName = WishedProfiles.has(m.memberDid)
          ? WishedProfiles.get(m.memberDid).name
          : "";
        return {
          key: m.memberKey,
          name: strTrim(profName).length > 0 ? profName : m.memberDid,
        };
      })
      .aggregate({
        groupBy: ["name"],
        measures: [{ name: "sameNameCount", kind: "count" }],
      });

    return scan(RoomMembers)
      .filter((m) => m.roomId === env.roomId && m.accessLevel !== "REVOKED")
      .leftJoin(WishedProfiles, "memberDid", "principalDid", {
        rightPrefix: "prof",
      })
      .map((m) => {
        const didLen = strGraphemeCount(m.memberDid);
        const tailStart = didLen > 6 ? didLen - 6 : 0;
        const shortDidMark = "…" +
          strCodepointSlice(m.memberDid, tailStart, didLen);
        const resolvedName = strTrim(m.profName).length > 0
          ? m.profName
          : m.memberDid;
        return {
          memberKey: m.memberKey,
          roomId: m.roomId,
          memberDid: m.memberDid,
          name: resolvedName,
          avatar: strTrim(m.profAvatar).length > 0 ? m.profAvatar : "💬",
          accessLevel: m.accessLevel,
          isOwner: m.accessLevel === "OWNER",
          joinedAt: m.joinedAt,
          shortDidMark,
        };
      })
      .leftJoin(dupCounts, "name", "name", { rightPrefix: "dup" })
      .map((m) => ({
        memberKey: m.memberKey,
        roomId: m.roomId,
        memberDid: m.memberDid,
        name: m.name,
        displayName: m.dupSameNameCount > 1
          ? m.name + " " + m.shortDidMark
          : m.name,
        hasDuplicateName: m.dupSameNameCount > 1,
        avatar: m.avatar,
        accessLevel: m.accessLevel,
        isOwner: m.isOwner,
        joinedAt: m.joinedAt,
        shortDidMark: m.shortDidMark,
      }))
      .topK("memberKey", "asc", 100);
  },
);

/**
 * Room-scoped main conversation stream view (`m.shownIn !== "thread"`) joining
 * live `#profile` faces, duplicate-name `…<last6>` marks, quoted previews,
 * thread reply counts, 50-codepoint fallback thread titles, deduplicated emoji
 * reaction tallies, and per-message viewer rights inside `.wasm`.
 */
export const roomMainMessagesView = defineView(
  "roomMainMessagesView",
  {
    params: [
      { name: "roomId", kind: "utf8" },
      { name: "viewerDid", kind: "utf8", systemBinding: "viewerDid" },
    ],
  },
  (env) => {
    const memberNames = scan(RoomMembers)
      .filter((m) => m.roomId === env.roomId && m.accessLevel !== "REVOKED")
      .map((m) => {
        const profName = WishedProfiles.has(m.memberDid)
          ? WishedProfiles.get(m.memberDid).name
          : "";
        return {
          key: m.memberKey,
          baseName: strTrim(profName).length > 0 ? profName : m.memberDid,
        };
      })
      .aggregate({
        groupBy: ["baseName"],
        measures: [{ name: "sameNameCount", kind: "count" }],
      });

    const replyStats = scan(Messages)
      .filter((t) => t.threadRootId.length > 0 && t.roomId === env.roomId)
      .aggregate({
        groupBy: ["threadRootId"],
        measures: [
          { name: "replyCount", kind: "count" },
          {
            name: "latestReplyNsecRaw",
            kind: "max_i64",
            valueColumn: "sentAtNsec",
          },
        ],
      })
      .map((s) => ({
        threadRootId: s.threadRootId,
        replyCount: s.replyCount,
        latestReplyNsec: isNull(s.latestReplyNsecRaw)
          ? 0
          : s.latestReplyNsecRaw,
      }));

    const dedupReactions = scan(Reactions)
      .filter((rx) => rx.roomId === env.roomId)
      .map((rx) => ({
        key: rx.reactionId,
        targetMsgId: rx.targetMsgId,
        emoji: rx.emoji,
        issuerDid: rx.issuerDid,
      }))
      .distinct(["targetMsgId", "emoji", "issuerDid"])
      .map((d) => ({
        key: d.targetMsgId + ":" + d.emoji + ":" + d.issuerDid,
        targetMsgId: d.targetMsgId,
        emoji: d.emoji,
        issuerDid: d.issuerDid,
        mineCount: d.issuerDid === env.viewerDid ? 1 : 0,
      }));

    const perEmojiReactions = dedupReactions
      .aggregate({
        groupBy: ["targetMsgId", "emoji"],
        measures: [
          { name: "emojiCount", kind: "count" },
          { name: "mineHits", kind: "sum_i64", valueColumn: "mineCount" },
        ],
      })
      .map((g) => ({
        key: g.targetMsgId + ":" + g.emoji,
        targetMsgId: g.targetMsgId,
        badge: g.emoji +
          " " +
          i64ToUtf8(g.emojiCount) +
          (g.mineHits > 0 ? " ★" : ""),
        emojiCount: g.emojiCount,
      }));

    const liveReactionTallies = perEmojiReactions.aggregate({
      groupBy: ["targetMsgId"],
      measures: [
        {
          name: "reactionsSummary",
          kind: "string_agg",
          valueColumn: "badge",
          separator: " · ",
        },
        {
          name: "totalReactions",
          kind: "sum_i64",
          valueColumn: "emojiCount",
        },
      ],
    });

    return scan(Messages)
      .filter((m) => m.roomId === env.roomId && m.shownIn !== "thread")
      .topK("sentAtNsec", "desc", 50)
      .filter((m) => effectiveAccessLevel(m.roomId, env.viewerDid) !== "NONE")
      .leftJoin(WishedProfiles, "authorDid", "principalDid", {
        rightPrefix: "prof",
      })
      .map((m) => {
        const baseAuthorName = strTrim(m.profName).length > 0
          ? m.profName
          : m.authorName.length > 0
          ? m.authorName
          : m.authorDid;
        return {
          msgId: m.msgId,
          roomId: m.roomId,
          authorDid: m.authorDid,
          baseAuthorName,
          profAvatar: m.profAvatar,
          body: m.body,
          isDeleted: m.isDeleted,
          isObliterated: m.isObliterated,
          sentAtIso: m.sentAtIso,
          sentAtNsec: m.sentAtNsec,
          editedAtNsec: m.editedAtNsec,
          quotesMsgId: m.quotesMsgId,
          threadRootId: m.threadRootId,
          shownIn: m.shownIn,
          topicMentions: m.topicMentions,
          threadLookupKey: m.roomId + ":" + m.msgId,
        };
      })
      .leftJoin(memberNames, "baseAuthorName", "baseName", {
        rightPrefix: "dup",
      })
      .leftJoin(replyStats, "msgId", "threadRootId", {
        rightPrefix: "rep",
      })
      .leftJoin(ThreadMeta, "threadLookupKey", "threadKey", {
        rightPrefix: "tm",
      })
      .leftJoin(liveReactionTallies, "msgId", "targetMsgId", {
        rightPrefix: "rx",
      })
      .map((m) => {
        const didLen = strGraphemeCount(m.authorDid);
        const tailStart = didLen > 6 ? didLen - 6 : 0;
        const shortDidMark = "…" +
          strCodepointSlice(m.authorDid, tailStart, didLen);
        const authorName = m.isObliterated
          ? "Removed user"
          : m.dupSameNameCount > 1
          ? m.baseAuthorName + " " + shortDidMark
          : m.baseAuthorName;
        const authorAvatar = m.isObliterated
          ? "🚫"
          : strTrim(m.profAvatar).length > 0
          ? m.profAvatar
          : "💬";
        const displayBody = m.isObliterated
          ? "[Message removed]"
          : m.isDeleted
          ? "[Message deleted]"
          : m.body;
        const threadTitle = strTrim(m.tmTitle).length > 0
          ? m.tmTitle
          : m.repReplyCount > 0
          ? strCodepointSlice(displayBody, 0, 50)
          : "";

        let quotedAuthorName = "";
        let quotedBody = "";
        if (m.quotesMsgId.length > 0 && Messages.has(m.quotesMsgId)) {
          const q = Messages.get(m.quotesMsgId);
          if (q.roomId === m.roomId) {
            const qProfName = WishedProfiles.has(q.authorDid)
              ? WishedProfiles.get(q.authorDid).name
              : "";
            quotedAuthorName = q.isObliterated
              ? "Removed user"
              : strTrim(qProfName).length > 0
              ? qProfName
              : q.authorName.length > 0
              ? q.authorName
              : q.authorDid;
            quotedBody = q.isObliterated
              ? "[Message removed]"
              : q.isDeleted
              ? "[Message deleted]"
              : strCodepointSlice(q.body, 0, 100);
          }
        }

        const viewerAccess = effectiveAccessLevel(m.roomId, env.viewerDid);
        const canWrite = viewerAccess === "OWNER" || viewerAccess === "WRITE";
        const isLive = !m.isDeleted && !m.isObliterated;
        const isAuthor = m.authorDid === env.viewerDid;

        let canObliterate = false;
        if (!m.isObliterated && Rooms.has(m.roomId)) {
          const room = Rooms.get(m.roomId);
          if (room.kind === "direct") {
            canObliterate = canWrite && isAuthor;
          } else {
            canObliterate = viewerAccess === "OWNER" &&
              room.ownersMayObliterate;
          }
        }

        return {
          msgId: m.msgId,
          roomId: m.roomId,
          authorDid: m.authorDid,
          authorName,
          authorAvatar,
          shortDidMark,
          body: displayBody,
          rawBody: isLive ? m.body : "",
          isDeleted: m.isDeleted,
          isObliterated: m.isObliterated,
          sentAtIso: m.sentAtIso,
          sentAtNsec: m.sentAtNsec,
          editedAtNsec: m.editedAtNsec,
          quotesMsgId: m.quotesMsgId,
          quotedAuthorName,
          quotedBody,
          threadRootId: m.threadRootId,
          shownIn: m.shownIn,
          topicMentions: m.topicMentions,
          replyCount: m.repReplyCount,
          latestReplyNsec: m.repLatestReplyNsec,
          threadTitle,
          reactionsSummary: isLive ? m.rxReactionsSummary : "",
          reactionCount: isLive ? m.rxTotalReactions : 0,
          canEdit: canWrite && isLive && isAuthor,
          canDelete: canWrite && isLive && isAuthor,
          canObliterate,
          canReact: canWrite && isLive,
        };
      })
      .topK("sentAtNsec", "asc", 50);
  },
);

/**
 * Parameterized flat-thread drawer view returning the thread root and all
 * replies in chronological order joined with `#profile` faces and reactions.
 */
export const threadMessagesView = defineView(
  "threadMessagesView",
  {
    params: [
      { name: "roomId", kind: "utf8" },
      { name: "threadRootId", kind: "utf8" },
      { name: "viewerDid", kind: "utf8", systemBinding: "viewerDid" },
    ],
  },
  (env) => {
    const dedupReactions = scan(Reactions)
      .filter((rx) => rx.roomId === env.roomId)
      .map((rx) => ({
        key: rx.reactionId,
        targetMsgId: rx.targetMsgId,
        emoji: rx.emoji,
        issuerDid: rx.issuerDid,
      }))
      .distinct(["targetMsgId", "emoji", "issuerDid"])
      .map((d) => ({
        key: d.targetMsgId + ":" + d.emoji + ":" + d.issuerDid,
        targetMsgId: d.targetMsgId,
        emoji: d.emoji,
        issuerDid: d.issuerDid,
        mineCount: d.issuerDid === env.viewerDid ? 1 : 0,
      }));

    const perEmojiReactions = dedupReactions
      .aggregate({
        groupBy: ["targetMsgId", "emoji"],
        measures: [
          { name: "emojiCount", kind: "count" },
          { name: "mineHits", kind: "sum_i64", valueColumn: "mineCount" },
        ],
      })
      .map((g) => ({
        key: g.targetMsgId + ":" + g.emoji,
        targetMsgId: g.targetMsgId,
        badge: g.emoji +
          " " +
          i64ToUtf8(g.emojiCount) +
          (g.mineHits > 0 ? " ★" : ""),
        emojiCount: g.emojiCount,
      }));

    const liveReactionTallies = perEmojiReactions.aggregate({
      groupBy: ["targetMsgId"],
      measures: [
        {
          name: "reactionsSummary",
          kind: "string_agg",
          valueColumn: "badge",
          separator: " · ",
        },
        {
          name: "totalReactions",
          kind: "sum_i64",
          valueColumn: "emojiCount",
        },
      ],
    });

    return scan(Messages)
      .filter(
        (m) =>
          env.threadRootId.length > 0 &&
          m.roomId === env.roomId &&
          (m.msgId === env.threadRootId ||
            m.threadRootId === env.threadRootId) &&
          effectiveAccessLevel(m.roomId, env.viewerDid) !== "NONE",
      )
      .leftJoin(WishedProfiles, "authorDid", "principalDid", {
        rightPrefix: "prof",
      })
      .leftJoin(liveReactionTallies, "msgId", "targetMsgId", {
        rightPrefix: "rx",
      })
      .map((m) => {
        const isLive = !m.isDeleted && !m.isObliterated;
        const authorName = m.isObliterated
          ? "Removed user"
          : strTrim(m.profName).length > 0
          ? m.profName
          : m.authorName.length > 0
          ? m.authorName
          : m.authorDid;
        const authorAvatar = m.isObliterated
          ? "🚫"
          : strTrim(m.profAvatar).length > 0
          ? m.profAvatar
          : "💬";
        const displayBody = m.isObliterated
          ? "[Message removed]"
          : m.isDeleted
          ? "[Message deleted]"
          : m.body;
        const viewerAccess = effectiveAccessLevel(m.roomId, env.viewerDid);
        const canWrite = viewerAccess === "OWNER" || viewerAccess === "WRITE";
        const isAuthor = m.authorDid === env.viewerDid;

        let canObliterate = false;
        if (!m.isObliterated && Rooms.has(m.roomId)) {
          const room = Rooms.get(m.roomId);
          if (room.kind === "direct") {
            canObliterate = canWrite && isAuthor;
          } else {
            canObliterate = viewerAccess === "OWNER" &&
              room.ownersMayObliterate;
          }
        }

        return {
          msgId: m.msgId,
          roomId: m.roomId,
          isThreadRoot: m.msgId === env.threadRootId,
          authorDid: m.authorDid,
          authorName,
          authorAvatar,
          body: displayBody,
          isDeleted: m.isDeleted,
          isObliterated: m.isObliterated,
          sentAtIso: m.sentAtIso,
          sentAtNsec: m.sentAtNsec,
          reactionsSummary: isLive ? m.rxReactionsSummary : "",
          reactionCount: isLive ? m.rxTotalReactions : 0,
          canEdit: canWrite && isLive && isAuthor,
          canDelete: canWrite && isLive && isAuthor,
          canObliterate,
          canReact: canWrite && isLive,
        };
      })
      .topK("sentAtNsec", "asc", 100);
  },
);

/** Stand-off `Reactions` view per target message evaluated via `withAspect`. */
export const messageReactions = defineView(
  "messageReactions",
  scan(ReactionTargets).withAspect(Reactions, {
    leftCapColumn: "msgCap",
    cardinality: "many",
    acceptScope: "anySpaceMember",
    rowMode: "cleared",
  }),
  { keyLookupColumn: "msgId" },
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
    [NAME]: "FabriChat",
    [UI]: (
      <cf-theme>
        <div className="fabrichat-shell">
          <aside className="fabrichat-sidebar">
            <cf-hstack justify="between" align="center" gap="2">
              <strong>FabriChat</strong>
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
                {uiState("catalogFilter", "saved") === "saved"
                  ? "● Saved"
                  : "Saved"}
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
                {uiState("catalogFilter", "saved") === "archived"
                  ? "● Archived"
                  : "Archived"}
              </cf-button>
            </cf-hstack>

            <cf-vstack gap="2">
              <cf-each
                view={visibleRoomsView}
                params={{ catalogFilter: uiState("catalogFilter", "saved") }}
                key="roomId"
                empty={
                  <p className="cf-muted">No rooms in this catalog view.</p>
                }
              >
                {(r: ViewRow<typeof visibleRoomsView>) => (
                  <cf-card>
                    <cf-hstack justify="between" align="center" gap="2">
                      <cf-button
                        size="sm"
                        color={uiState("roomId", "fabrichat-general") ===
                            r.roomId
                          ? "primary"
                          : "neutral"}
                        variant={uiState("roomId", "fabrichat-general") ===
                            r.roomId
                          ? "solid"
                          : "ghost"}
                        onClick={setUiState({
                          roomId: r.roomId,
                          activeThreadRootId: "",
                          replyToMsgId: "",
                          editingMsgId: "",
                        })}
                      >
                        {(r.kind === "direct" ? "👤 " : "# ") + r.title}
                      </cf-button>
                      {r.requiresTeamOnly && (
                        <cf-badge variant="outline" color="primary" size="xs">
                          TeamEng
                        </cf-badge>
                      )}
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
              <cf-vstack gap="3">
                <cf-vstack gap="2">
                  <h4>Start Group Room</h4>
                  <cf-input
                    placeholder="Group room title"
                    value={uiState("newRoomTitle", "")}
                    oncf-input={bindUiState("newRoomTitle")}
                  />
                  <cf-hstack justify="between" align="center" gap="2">
                    <cf-button
                      size="sm"
                      color={uiState("newRoomTeamOnly", "") === "true"
                        ? "accent"
                        : "neutral"}
                      variant="outline"
                      onClick={setUiState({
                        newRoomTeamOnly:
                          uiState("newRoomTeamOnly", "") === "true"
                            ? ""
                            : "true",
                      })}
                    >
                      {uiState("newRoomTeamOnly", "") === "true"
                        ? "🔒 Team-only"
                        : "🌐 Public"}
                    </cf-button>
                    <cf-button
                      size="sm"
                      color="primary"
                      variant="solid"
                      onClick={createRoom(
                        {
                          title: uiState("newRoomTitle", ""),
                          joinable: true,
                          requiresTeamOnly:
                            uiState("newRoomTeamOnly", "") === "true",
                          ownersMayObliterate: true,
                        },
                        { clearUiState: ["newRoomTitle", "newRoomTeamOnly"] },
                      )}
                    >
                      Create Room
                    </cf-button>
                  </cf-hstack>
                </cf-vstack>

                <cf-vstack gap="2">
                  <h4>Open 1:1 Direct Chat</h4>
                  <cf-input
                    placeholder="Counterpart DID (did:key:...)"
                    value={uiState("dmPeerDid", "")}
                    oncf-input={bindUiState("dmPeerDid")}
                  />
                  <cf-input
                    placeholder="Optional DM label"
                    value={uiState("dmTitle", "")}
                    oncf-input={bindUiState("dmTitle")}
                  />
                  <cf-hstack justify="end" align="center">
                    <cf-button
                      size="sm"
                      color="primary"
                      variant="solid"
                      onClick={openDirectRoom(
                        {
                          counterpartDid: uiState("dmPeerDid", ""),
                          title: uiState("dmTitle", ""),
                        },
                        { clearUiState: ["dmPeerDid", "dmTitle"] },
                      )}
                    >
                      Open DM
                    </cf-button>
                  </cf-hstack>
                </cf-vstack>
              </cf-vstack>
            </section>
          </aside>

          <main className="fabrichat-main">
            <cf-each
              view={selectedRoomView}
              params={{ roomId: uiState("roomId", "fabrichat-general") }}
              key="roomId"
              empty={
                <p className="cf-muted">
                  Select or create a room from the sidebar.
                </p>
              }
            >
              {(room: ViewRow<typeof selectedRoomView>) => (
                <header className="fabrichat-room-header">
                  <cf-vstack gap="2">
                    <cf-hstack justify="between" align="center" gap="3">
                      <cf-hstack gap="2" align="center" wrap>
                        <h2>
                          {(room.kind === "direct" ? "👤 " : "# ") + room.title}
                        </h2>
                        {room.requiresTeamOnly && (
                          <cf-badge variant="solid" color="primary" size="sm">
                            TeamEng
                          </cf-badge>
                        )}
                        <cf-badge variant="outline" color="neutral" size="sm">
                          {"Role: " + room.accessLevel}
                        </cf-badge>
                      </cf-hstack>
                      <cf-hstack gap="2" align="center">
                        {room.canJoin && (
                          <cf-button
                            color="primary"
                            variant="solid"
                            size="sm"
                            onClick={joinJoinableRoom({ roomId: room.roomId })}
                          >
                            Join Room
                          </cf-button>
                        )}
                        <cf-button
                          color={room.catalogState === "archived"
                            ? "neutral"
                            : "danger"}
                          variant="outline"
                          size="sm"
                          onClick={setCatalogState({
                            roomId: room.roomId,
                            state: room.catalogState === "archived"
                              ? "saved"
                              : "archived",
                          })}
                        >
                          {room.catalogState === "archived"
                            ? "Unarchive"
                            : "Archive"}
                        </cf-button>
                      </cf-hstack>
                    </cf-hstack>

                    {room.canSend && (
                      <div
                        data-ui-pattern={CHAT_RETITLE_SURFACE}
                        data-ui-event-integrity={CHAT_RETITLE_SURFACE}
                        data-ui-action={CHAT_RETITLE_ACTION}
                      >
                        <cf-hstack gap="2" align="center">
                          <cf-input
                            placeholder="Rename room..."
                            value={uiState("renameRoomTitle", "")}
                            oncf-input={bindUiState("renameRoomTitle")}
                          />
                          <cf-button
                            color="neutral"
                            variant="outline"
                            size="md"
                            onClick={retitleRoom(
                              {
                                roomId: room.roomId,
                                title: uiState("renameRoomTitle", ""),
                              },
                              { clearUiState: ["renameRoomTitle"] },
                            )}
                          >
                            Rename Room
                          </cf-button>
                        </cf-hstack>
                      </div>
                    )}

                    {room.isOwner && room.kind !== "direct" && (
                      <div
                        data-ui-pattern={CHAT_ADD_MEMBER_SURFACE}
                        data-ui-event-integrity={CHAT_ADD_MEMBER_SURFACE}
                        data-ui-action={CHAT_ADD_MEMBER_ACTION}
                      >
                        <cf-hstack gap="2" align="center">
                          <cf-input
                            placeholder="Add member DID (did:key:...)"
                            value={uiState("newMemberDid", "")}
                            oncf-input={bindUiState("newMemberDid")}
                          />
                          <cf-button
                            color="neutral"
                            variant="outline"
                            size="md"
                            onClick={addMember(
                              {
                                roomId: room.roomId,
                                targetDid: uiState("newMemberDid", ""),
                                accessLevel: "WRITE",
                              },
                              { clearUiState: ["newMemberDid"] },
                            )}
                          >
                            Add Member
                          </cf-button>
                        </cf-hstack>
                      </div>
                    )}
                  </cf-vstack>
                </header>
              )}
            </cf-each>

            <section aria-label="Participants">
              <cf-hstack gap="2" align="center" wrap>
                <cf-each
                  view={roomParticipantsView}
                  params={{ roomId: uiState("roomId", "fabrichat-general") }}
                  key="memberKey"
                  empty={
                    <span className="cf-muted">No explicit members yet.</span>
                  }
                >
                  {(p: ViewRow<typeof roomParticipantsView>) => (
                    <cf-chip
                      size="sm"
                      color={p.isOwner ? "primary" : "neutral"}
                    >
                      {p.avatar +
                        " " +
                        p.displayName +
                        (p.isOwner ? " ★" : "")}
                    </cf-chip>
                  )}
                </cf-each>
              </cf-hstack>
            </section>

            <section aria-label="Messages">
              <cf-vstack gap="3">
                <cf-each
                  view={roomMainMessagesView}
                  params={{ roomId: uiState("roomId", "fabrichat-general") }}
                  key="msgId"
                  empty={
                    <p className="cf-muted">No messages yet. Say hello!</p>
                  }
                >
                  {(m: ViewRow<typeof roomMainMessagesView>) => (
                    <cf-card>
                      <cf-vstack gap="2">
                        <cf-hstack justify="between" align="center" gap="2">
                          <strong>{m.authorAvatar + " " + m.authorName}</strong>
                          <cf-hstack gap="2" align="center">
                            <span className="cf-muted">{m.sentAtIso}</span>
                            {m.editedAtNsec > 0 && !m.isDeleted && (
                              <cf-badge
                                variant="outline"
                                color="neutral"
                                size="xs"
                              >
                                edited
                              </cf-badge>
                            )}
                          </cf-hstack>
                        </cf-hstack>

                        {m.quotedBody.length > 0 && (
                          <blockquote>
                            <strong>{m.quotedAuthorName + ": "}</strong>
                            <span>{m.quotedBody}</span>
                          </blockquote>
                        )}

                        <p>{m.body}</p>

                        {m.reactionsSummary.length > 0 && (
                          <cf-hstack gap="2" align="center" wrap>
                            <cf-badge
                              variant="outline"
                              color="primary"
                              size="sm"
                            >
                              {m.reactionsSummary}
                            </cf-badge>
                          </cf-hstack>
                        )}

                        <cf-hstack
                          justify="between"
                          align="center"
                          gap="2"
                          wrap
                        >
                          {m.canReact
                            ? (
                              <div
                                data-ui-pattern={CHAT_REACT_SURFACE}
                                data-ui-event-integrity={CHAT_REACT_SURFACE}
                                data-ui-action={CHAT_REACT_ACTION}
                              >
                                <cf-hstack gap="1" align="center">
                                  <cf-button
                                    color="neutral"
                                    variant="ghost"
                                    size="sm"
                                    onClick={toggleReaction({
                                      roomId: m.roomId,
                                      messageId: m.msgId,
                                      emoji: "👍",
                                    })}
                                  >
                                    👍
                                  </cf-button>
                                  <cf-button
                                    color="neutral"
                                    variant="ghost"
                                    size="sm"
                                    onClick={toggleReaction({
                                      roomId: m.roomId,
                                      messageId: m.msgId,
                                      emoji: "❤️",
                                    })}
                                  >
                                    ❤️
                                  </cf-button>
                                  <cf-button
                                    color="neutral"
                                    variant="ghost"
                                    size="sm"
                                    onClick={toggleReaction({
                                      roomId: m.roomId,
                                      messageId: m.msgId,
                                      emoji: "🎉",
                                    })}
                                  >
                                    🎉
                                  </cf-button>
                                  <cf-button
                                    color="neutral"
                                    variant="ghost"
                                    size="sm"
                                    onClick={toggleReaction({
                                      roomId: m.roomId,
                                      messageId: m.msgId,
                                      emoji: "😂",
                                    })}
                                  >
                                    😂
                                  </cf-button>
                                  <cf-button
                                    color="neutral"
                                    variant="ghost"
                                    size="sm"
                                    onClick={toggleReaction({
                                      roomId: m.roomId,
                                      messageId: m.msgId,
                                      emoji: "👀",
                                    })}
                                  >
                                    👀
                                  </cf-button>
                                </cf-hstack>
                              </div>
                            )
                            : <span />}

                          <cf-hstack gap="1" align="center" wrap>
                            <cf-button
                              color="neutral"
                              variant="outline"
                              size="sm"
                              onClick={setUiState({ replyToMsgId: m.msgId })}
                            >
                              Reply
                            </cf-button>

                            <cf-button
                              color={m.replyCount > 0 ? "primary" : "neutral"}
                              variant="outline"
                              size="sm"
                              onClick={setUiState({
                                activeThreadRootId: m.msgId,
                                activeThreadTitle: m.threadTitle,
                              })}
                            >
                              {m.replyCount > 0
                                ? "Thread (" +
                                  m.replyCount +
                                  ") " +
                                  m.threadTitle
                                : "Start Thread"}
                            </cf-button>

                            {m.canEdit && (
                              <cf-button
                                color="neutral"
                                variant="ghost"
                                size="sm"
                                onClick={setUiState({
                                  editingMsgId: m.msgId,
                                  editDraftBody: m.rawBody,
                                })}
                              >
                                Edit
                              </cf-button>
                            )}

                            {m.canDelete && (
                              <span
                                data-ui-pattern={CHAT_DELETE_SURFACE}
                                data-ui-event-integrity={CHAT_DELETE_SURFACE}
                                data-ui-action={CHAT_DELETE_ACTION}
                              >
                                <cf-button
                                  color="danger"
                                  variant="outline"
                                  size="sm"
                                  onClick={deleteMessage({
                                    roomId: m.roomId,
                                    messageId: m.msgId,
                                  })}
                                >
                                  Delete
                                </cf-button>
                              </span>
                            )}

                            {m.canObliterate && (
                              <span
                                data-ui-pattern={CHAT_OBLITERATE_SURFACE}
                                data-ui-event-integrity={CHAT_OBLITERATE_SURFACE}
                                data-ui-action={CHAT_OBLITERATE_ACTION}
                              >
                                <cf-button
                                  color="danger"
                                  variant="ghost"
                                  size="sm"
                                  onClick={obliterateMessage({
                                    roomId: m.roomId,
                                    messageId: m.msgId,
                                  })}
                                >
                                  Obliterate
                                </cf-button>
                              </span>
                            )}
                          </cf-hstack>
                        </cf-hstack>

                        {m.canEdit &&
                          uiState("editingMsgId", "") === m.msgId && (
                          <div
                            data-ui-pattern={CHAT_EDIT_SURFACE}
                            data-ui-event-integrity={CHAT_EDIT_SURFACE}
                            data-ui-action={CHAT_EDIT_ACTION}
                          >
                            <cf-hstack gap="2" align="center">
                              <cf-input
                                placeholder="Edit message..."
                                value={uiState("editDraftBody", "")}
                                oncf-input={bindUiState("editDraftBody")}
                              />
                              <cf-button
                                color="primary"
                                variant="solid"
                                size="md"
                                onClick={editMessage(
                                  {
                                    roomId: m.roomId,
                                    messageId: m.msgId,
                                    newBody: uiState("editDraftBody", ""),
                                  },
                                  {
                                    clearUiState: [
                                      "editingMsgId",
                                      "editDraftBody",
                                    ],
                                  },
                                )}
                              >
                                Save Edit
                              </cf-button>
                              <cf-button
                                color="neutral"
                                variant="outline"
                                size="md"
                                onClick={setUiState({
                                  editingMsgId: "",
                                  editDraftBody: "",
                                })}
                              >
                                Cancel
                              </cf-button>
                            </cf-hstack>
                          </div>
                        )}
                      </cf-vstack>
                    </cf-card>
                  )}
                </cf-each>
              </cf-vstack>
            </section>

            <footer
              data-ui-pattern={CHAT_SEND_SURFACE}
              data-ui-event-integrity={CHAT_SEND_SURFACE}
              data-ui-action={CHAT_SEND_ACTION}
            >
              <cf-vstack gap="2">
                {uiState("replyToMsgId", "") !== "" && (
                  <cf-hstack justify="between" align="center" gap="2">
                    <span className="cf-muted">
                      {"Quoting message: " + uiState("replyToMsgId", "")}
                    </span>
                    <cf-button
                      color="neutral"
                      variant="ghost"
                      size="sm"
                      onClick={setUiState({ replyToMsgId: "" })}
                    >
                      Clear Quote
                    </cf-button>
                  </cf-hstack>
                )}

                <cf-hstack gap="2" align="end">
                  <cf-textarea
                    rows={2}
                    placeholder="Write a message (mentions like @top/1 are indexed)..."
                    value={uiState("draftMessageBody", "")}
                    oncf-input={bindUiState("draftMessageBody")}
                  />
                  <cf-button
                    color="primary"
                    variant="solid"
                    size="md"
                    onClick={sendMessage(
                      {
                        roomId: uiState("roomId", "fabrichat-general"),
                        body: uiState("draftMessageBody", ""),
                        quotesMsgId: uiState("replyToMsgId", ""),
                      },
                      { clearUiState: ["draftMessageBody", "replyToMsgId"] },
                    )}
                  >
                    Send
                  </cf-button>
                </cf-hstack>
              </cf-vstack>
            </footer>
          </main>

          {uiState("activeThreadRootId", "") !== "" && (
            <aside className="fabrichat-thread-drawer">
              <cf-vstack gap="3">
                <cf-hstack justify="between" align="center" gap="2">
                  <h3>
                    {uiState("activeThreadTitle", "") !== ""
                      ? "Thread: " + uiState("activeThreadTitle", "")
                      : "Thread"}
                  </h3>
                  <cf-button
                    color="neutral"
                    variant="outline"
                    size="sm"
                    onClick={setUiState({
                      activeThreadRootId: "",
                      activeThreadTitle: "",
                    })}
                  >
                    Close Thread
                  </cf-button>
                </cf-hstack>

                <div
                  data-ui-pattern={CHAT_RETITLE_SURFACE}
                  data-ui-event-integrity={CHAT_RETITLE_SURFACE}
                  data-ui-action={CHAT_RETITLE_ACTION}
                >
                  <cf-hstack gap="2" align="center">
                    <cf-input
                      placeholder="Rename thread..."
                      value={uiState("renameThreadTitle", "")}
                      oncf-input={bindUiState("renameThreadTitle")}
                    />
                    <cf-button
                      color="neutral"
                      variant="outline"
                      size="md"
                      onClick={retitleThread(
                        {
                          roomId: uiState("roomId", "fabrichat-general"),
                          threadRootId: uiState("activeThreadRootId", ""),
                          title: uiState("renameThreadTitle", ""),
                        },
                        { clearUiState: ["renameThreadTitle"] },
                      )}
                    >
                      Rename Thread
                    </cf-button>
                  </cf-hstack>
                </div>

                <cf-vstack gap="2">
                  <cf-each
                    view={threadMessagesView}
                    params={{
                      roomId: uiState("roomId", "fabrichat-general"),
                      threadRootId: uiState("activeThreadRootId", ""),
                    }}
                    key="msgId"
                    empty={<p className="cf-muted">No thread messages.</p>}
                  >
                    {(tm: ViewRow<typeof threadMessagesView>) => (
                      <cf-card>
                        <cf-vstack gap="1">
                          <cf-hstack justify="between" align="center" gap="2">
                            <strong>
                              {tm.authorAvatar + " " + tm.authorName}
                            </strong>
                            {tm.isThreadRoot && (
                              <cf-badge
                                variant="outline"
                                color="primary"
                                size="xs"
                              >
                                Root
                              </cf-badge>
                            )}
                          </cf-hstack>
                          <p>{tm.body}</p>
                          {tm.reactionsSummary.length > 0 && (
                            <cf-hstack gap="1" align="center" wrap>
                              <cf-badge
                                variant="outline"
                                color="neutral"
                                size="xs"
                              >
                                {tm.reactionsSummary}
                              </cf-badge>
                            </cf-hstack>
                          )}
                        </cf-vstack>
                      </cf-card>
                    )}
                  </cf-each>
                </cf-vstack>

                <div
                  data-ui-pattern={CHAT_SEND_SURFACE}
                  data-ui-event-integrity={CHAT_SEND_SURFACE}
                  data-ui-action={CHAT_SEND_ACTION}
                >
                  <cf-hstack gap="2" align="end">
                    <cf-textarea
                      rows={2}
                      placeholder="Reply in thread..."
                      value={uiState("draftThreadReply", "")}
                      oncf-input={bindUiState("draftThreadReply")}
                    />
                    <cf-button
                      color="primary"
                      variant="solid"
                      size="md"
                      onClick={sendMessage(
                        {
                          roomId: uiState("roomId", "fabrichat-general"),
                          body: uiState("draftThreadReply", ""),
                          threadRootId: uiState("activeThreadRootId", ""),
                        },
                        { clearUiState: ["draftThreadReply"] },
                      )}
                    >
                      Reply in Thread
                    </cf-button>
                  </cf-hstack>
                </div>
              </cf-vstack>
            </aside>
          )}
        </div>
      </cf-theme>
    ),
    createRoom,
    openDirectRoom,
    joinJoinableRoom,
    addMember,
    configureRoomAccess,
    setCatalogState,
    retitleRoom,
    retitleThread,
    sendMessage,
    editMessage,
    deleteMessage,
    obliterateMessage,
    toggleReaction,
    reactMessage,
    unreactMessage,
    visibleRoomsView,
    selectedRoomView,
    roomParticipantsView,
    roomMainMessagesView,
    threadMessagesView,
    messageReactions,
    userCatalogView,
  };
});
