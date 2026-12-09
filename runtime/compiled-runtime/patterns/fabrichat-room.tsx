/**
 * Pure untrusted `FabriChatRoom` pattern module compiled ahead-of-time via
 * `compilePatternSource()` into a zero-legacy `PlanBundle` enforcing all 8
 * `<TrustedSurface>` gesture bindings, per-room `SpaceAccess` (`OWNER` /
 * `WRITE` / `READ`), kernel `authored-by` message/reaction ownership, flat
 * threads, single-emoji validation, and `.uhot` per-user `UserCatalog`s inside
 * Safe-Rust `.wasm` `SsaVm` and `DemandIvmEngine`.
 */

import {
  assert,
  capEq,
  type CapHandle,
  capHandleId,
  capTargetSpace,
  defineHandler,
  defineRelation,
  defineStatement,
  defineView,
  i64ToUtf8,
  isNull,
  isSingleEmoji,
  mintCap,
  NAME,
  pattern,
  regexExtractAll,
  scan,
  strTrim,
  UI,
  wish,
} from "../src/stdlib/pattern-dsl.ts";

export const CHAT_SEND_SURFACE = "ChatSendSurface";
export const CHAT_SEND_ACTION = "ChatSend";
export const CHAT_EDIT_SURFACE = "ChatEditSurface";
export const CHAT_EDIT_ACTION = "ChatEdit";
export const CHAT_DELETE_SURFACE = "ChatDeleteSurface";
export const CHAT_DELETE_ACTION = "ChatDelete";
export const CHAT_OBLITERATE_SURFACE = "ChatObliterateSurface";
export const CHAT_OBLITERATE_ACTION = "ChatObliterate";
export const CHAT_REACT_SURFACE = "ChatReactSurface";
export const CHAT_REACT_ACTION = "ChatReact";
export const CHAT_UNREACT_ACTION = "ChatUnreact";
export const CHAT_START_SURFACE = "ChatStartSurface";
export const CHAT_START_ACTION = "ChatStart";
export const CHAT_ADD_MEMBER_SURFACE = "ChatAddMemberSurface";
export const CHAT_ADD_MEMBER_ACTION = "ChatAddMember";
export const CHAT_RETITLE_SURFACE = "ChatRetitleSurface";
export const CHAT_RETITLE_ACTION = "ChatRetitle";

const REACTION_FIELD_SEP = "||CF||";
const CHAT_TOP_MENTION_NFA = "^@top/[0-9]+|[^A-Za-z0-9_/]@top/[0-9]+";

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

/** `Messages` relation keyed by opaque `of:fid1:...` `msgId`. */
export const Messages = defineRelation("messages", {
  relationId: 24,
  primaryKey: "msgId",
  writeAuthorizedPrincipals: ["*"],
  stampAuthoredByCaller: true,
  columns: {
    msgId: "utf8",
    roomId: "utf8",
    roomCap: "cap_read",
    msgCap: "cap_read",
    authorDid: "utf8",
    authorProfileId: { kind: "utf8", nullable: true },
    authorProfileCap: { kind: "cap", nullable: true },
    body: { kind: "utf8", nullable: true },
    sentAtNsec: "i64",
    editedAtNsec: { kind: "i64", nullable: true },
    quotesCap: { kind: "cap", nullable: true },
    threadRootCap: { kind: "cap", nullable: true },
    shownIn: "utf8",
    topicMentions: "utf8",
    attachmentsJson: "utf8",
  },
});

/** Explicit thread title relation keyed by `roomId + ":" + rootMsgId`. */
export const ThreadInfo = defineRelation("threadInfo", {
  relationId: 25,
  primaryKey: "threadKey",
  writeAuthorizedPrincipals: ["*"],
  stampAuthoredByCaller: true,
  columns: {
    threadKey: "utf8",
    roomId: "utf8",
    rootCap: "cap_read",
    title: "utf8",
  },
});

/** Audited stand-off `Reactions` statement table stamped `authored-by`. */
export const Reactions = defineStatement("reactions", {
  relationId: 26,
  primaryKey: "reactionId",
  skipPolicy: "audited",
  writeAuthorizedPrincipals: ["*"],
  stampAuthoredByCaller: true,
  columns: {
    reactionId: "utf8",
    subjectCap: "cap_read",
    targetCap: "cap_read",
    roomSpaceDid: "utf8",
    emoji: "utf8",
    authorProfileId: "utf8",
    sentAtNsec: "i64",
    payload: "utf8",
    issuerDid: "utf8",
  },
  statementKeyColumns: {
    subject: "subjectCap",
    target: "targetCap",
    issuer: "issuerDid",
    id: "reactionId",
    payload: "payload",
  },
});

/** Sparse public target-anchor relation indexing reacted message handles. */
export const ReactionTargets = defineRelation("reactionTargets", {
  relationId: 27,
  primaryKey: "msgId",
  writeAuthorizedPrincipals: ["*"],
  columns: {
    msgId: "utf8",
    msgCap: "cap_read",
  },
});

/** Creates a standalone group room (`ChatStartSurface` / `ChatStart`). */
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

/** Opens a 1:1 `"direct"` room (`ChatStartSurface` / `ChatStart`). */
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

/** Sets or revokes a principal's `RoomMembers` access role inside `.wasm`. */
export const configureRoomAccess = defineHandler(
  "configureRoomAccess",
  {
    params: [
      { name: "roomId", kind: "utf8" },
      { name: "targetDid", kind: "utf8" },
      { name: "accessLevel", kind: "utf8" },
    ],
    returnType: "utf8",
  },
  ({ roomId, targetDid, accessLevel }) => {
    assert(Rooms.has(roomId), "ROOM_NOT_FOUND", "Room not found");
    const memberKey = roomId + "\u0000" + targetDid;
    if (accessLevel === "NONE") {
      if (RoomMembers.has(memberKey)) {
        RoomMembers.delete(memberKey);
      }
      return "NONE";
    }
    RoomMembers.set(memberKey, {
      memberKey,
      roomId,
      principalDid: targetDid,
      accessLevel,
    });
    return accessLevel;
  },
);

/** Joins a `joinable` group room (`WRITE` access + `.uhot` catalog entry). */
export const joinJoinableRoom = defineHandler(
  "joinJoinableRoom",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "roomId", kind: "utf8" },
      { name: "callerHasTeamEng", kind: "bool" },
    ],
    returnType: "utf8",
  },
  ({ callerDid, roomId, callerHasTeamEng }) => {
    assert(Rooms.has(roomId), "ROOM_NOT_FOUND", "Room not found");
    const room = Rooms.get(roomId);
    assert(
      room.joinable && room.kind !== "direct",
      "INVITE_ONLY",
      "Room is invite-only",
    );
    if (room.requiresTeamEng) {
      assert(
        callerHasTeamEng,
        "TEAM_ENG_REQUIRED",
        "Room requires TeamEng clearance",
      );
    }
    const memberKey = roomId + "\u0000" + callerDid;
    if (!RoomMembers.has(memberKey)) {
      RoomMembers.set(memberKey, {
        memberKey,
        roomId,
        principalDid: callerDid,
        accessLevel: "WRITE",
      });
    }
    const catalogKey = callerDid + ":" + roomId;
    UserCatalog.set(
      catalogKey,
      {
        catalogKey,
        principalDid: callerDid,
        roomId,
        roomCap: room.roomCap,
        state: "saved",
        lastTitle: room.title,
      },
      2,
    );
    return roomId;
  },
);

/** Adds a member to a group room (`ChatAddMemberSurface` / `ChatAddMember`). */
export const addMember = defineHandler(
  "addMember",
  {
    params: [
      { name: "roomId", kind: "utf8" },
      { name: "targetDid", kind: "utf8" },
      { name: "accessLevel", kind: "utf8" },
    ],
    returnType: "utf8",
    trustedSurface: {
      surfaceId: CHAT_ADD_MEMBER_SURFACE,
      actionId: CHAT_ADD_MEMBER_ACTION,
    },
    spaceAccessCheck: {
      memberRelation: RoomMembers,
      roomIdParam: "roomId",
      accessSlot: "accessLevel",
      minLevel: "OWNER",
    },
  },
  ({ roomId, targetDid, accessLevel }) => {
    assert(Rooms.has(roomId), "ROOM_NOT_FOUND", "Room not found");
    const room = Rooms.get(roomId);
    assert(
      room.kind !== "direct",
      "DIRECT_FIXED_PAIR",
      "Direct chats have a fixed pair of participants.",
    );
    const memberKey = roomId + "\u0000" + targetDid;
    RoomMembers.set(memberKey, {
      memberKey,
      roomId,
      principalDid: targetDid,
      accessLevel,
    });
    return memberKey;
  },
);

/** Retitles a room (`ChatRetitleSurface` / `ChatRetitle`). */
export const retitleRoom = defineHandler(
  "retitleRoom",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "roomId", kind: "utf8" },
      { name: "title", kind: "utf8" },
      { name: "catalogState", kind: "utf8" },
    ],
    returnType: "utf8",
    trustedSurface: {
      surfaceId: CHAT_RETITLE_SURFACE,
      actionId: CHAT_RETITLE_ACTION,
    },
    spaceAccessCheck: {
      memberRelation: RoomMembers,
      roomIdParam: "roomId",
      accessSlot: "accessLevel",
      minLevel: "WRITE",
    },
  },
  ({ callerDid, roomId, title, catalogState }) => {
    const cleanTitle = strTrim(title);
    assert(
      cleanTitle.length > 0,
      "EMPTY_ROOM_TITLE",
      "Room title cannot be empty",
    );
    assert(Rooms.has(roomId), "ROOM_NOT_FOUND", "Room not found");
    const room = Rooms.get(roomId);
    Rooms.set(roomId, {
      ...room,
      title: cleanTitle,
    });
    const catalogKey = callerDid + ":" + roomId;
    UserCatalog.set(
      catalogKey,
      {
        catalogKey,
        principalDid: callerDid,
        roomId,
        roomCap: room.roomCap,
        state: catalogState === "archived" ? "archived" : "saved",
        lastTitle: cleanTitle,
      },
      2,
    );
    return cleanTitle;
  },
);

/** Retitles a flat thread root (`ChatRetitleSurface` / `ChatRetitle`). */
export const retitleThread = defineHandler(
  "retitleThread",
  {
    params: [
      { name: "roomId", kind: "utf8" },
      { name: "threadRootCap", kind: "cap_read" },
      { name: "title", kind: "utf8" },
    ],
    returnType: "utf8",
    trustedSurface: {
      surfaceId: CHAT_RETITLE_SURFACE,
      actionId: CHAT_RETITLE_ACTION,
    },
    spaceAccessCheck: {
      memberRelation: RoomMembers,
      roomIdParam: "roomId",
      accessSlot: "accessLevel",
      minLevel: "WRITE",
    },
  },
  ({ roomId, threadRootCap, title }) => {
    assert(Rooms.has(roomId), "ROOM_NOT_FOUND", "Room not found");
    const room = Rooms.get(roomId);
    assert(
      capTargetSpace(threadRootCap) === room.roomSpaceDid,
      "CROSS_SPACE_THREAD",
      "That message isn't in this chat.",
    );
    const rootId = capHandleId(threadRootCap);
    assert(
      Messages.has(rootId),
      "ROOT_NOT_FOUND",
      "That message isn't in this chat.",
    );
    const rootMsg = Messages.get(rootId);
    assert(
      capHandleId(rootMsg.roomCap) === roomId,
      "ROOT_WRONG_ROOM",
      "That message isn't in this chat.",
    );
    assert(
      isNull(rootMsg.threadRootCap),
      "NESTED_THREAD_FORBIDDEN",
      "That message is in a thread, so it can't start one.",
    );
    const cleanTitle = strTrim(title);
    assert(
      cleanTitle.length > 0,
      "EMPTY_THREAD_TITLE",
      "A thread's title needs some text.",
    );
    const threadKey = roomId + ":" + rootId;
    ThreadInfo.set(threadKey, {
      threadKey,
      roomId,
      rootCap: threadRootCap,
      title: cleanTitle,
    });
    return cleanTitle;
  },
);

/** Sends a message (`ChatSendSurface` / `ChatSend`) with `checkedReply` in `.wasm`. */
export const sendMessage = defineHandler(
  "sendMessage",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "roomId", kind: "utf8" },
      { name: "body", kind: "utf8" },
      { name: "authorProfileId", kind: "utf8" },
      { name: "authorProfileCap", kind: "cap_read" },
      { name: "attachmentsJson", kind: "utf8" },
      { name: "hasAttachment", kind: "bool" },
      { name: "sentAtNsec", kind: "i64" },
      { name: "alsoToMain", kind: "bool" },
      { name: "quotesCap", kind: "cap_read", optional: true },
      { name: "threadRootCap", kind: "cap_read", optional: true },
      { name: "threadTitle", kind: "utf8", optional: true },
      { name: "seedCap", kind: "cap_read", optional: true },
    ],
    returnType: "utf8",
    maxFuel: 45_000,
    trustedSurface: {
      surfaceId: CHAT_SEND_SURFACE,
      actionId: CHAT_SEND_ACTION,
    },
    spaceAccessCheck: {
      memberRelation: RoomMembers,
      roomIdParam: "roomId",
      accessSlot: "accessLevel",
      minLevel: "WRITE",
    },
  },
  ({
    callerDid,
    roomId,
    body,
    authorProfileId,
    authorProfileCap,
    attachmentsJson,
    hasAttachment,
    sentAtNsec,
    alsoToMain,
    quotesCap,
    threadRootCap,
    threadTitle,
    seedCap,
  }) => {
    assert(Rooms.has(roomId), "ROOM_NOT_FOUND", "Room not found");
    const room = Rooms.get(roomId);
    const expectedSpaceDid = room.roomSpaceDid;

    const cleanBody = strTrim(body);
    assert(
      cleanBody.length > 0 || hasAttachment,
      "EMPTY_MESSAGE",
      "A message needs some text or an attachment.",
    );

    if (!isNull(threadRootCap)) {
      assert(
        capTargetSpace(threadRootCap) === expectedSpaceDid,
        "CROSS_SPACE_THREAD",
        "That message isn't in this chat.",
      );
      const rootId = capHandleId(threadRootCap);
      assert(
        Messages.has(rootId),
        "ROOT_NOT_FOUND",
        "That message isn't in this chat.",
      );
      const parentRow = Messages.get(rootId);
      assert(
        capHandleId(parentRow.roomCap) === roomId,
        "ROOT_WRONG_ROOM",
        "That message isn't in this chat.",
      );
      assert(
        isNull(parentRow.threadRootCap),
        "NESTED_THREAD_FORBIDDEN",
        "That message is in a thread, so it can't start one.",
      );
    }

    if (!isNull(quotesCap)) {
      assert(
        capTargetSpace(quotesCap) === expectedSpaceDid,
        "CROSS_SPACE_QUOTE",
        "That message isn't in this chat.",
      );
      const quoteId = capHandleId(quotesCap);
      assert(
        Messages.has(quoteId),
        "QUOTE_NOT_FOUND",
        "That message isn't in this chat.",
      );
      const quoteRow = Messages.get(quoteId);
      assert(
        capHandleId(quoteRow.roomCap) === roomId,
        "QUOTE_WRONG_ROOM",
        "That message isn't in this chat.",
      );

      if (!isNull(threadRootCap)) {
        let sameThread = capEq(quotesCap, threadRootCap);
        if (!sameThread && !isNull(quoteRow.threadRootCap)) {
          sameThread = capEq(quoteRow.threadRootCap, threadRootCap);
        }
        assert(
          sameThread,
          "QUOTE_OUTSIDE_THREAD",
          "A reply in a thread can quote only a message of that thread.",
        );
      } else {
        assert(
          quoteRow.shownIn !== "thread",
          "QUOTE_THREAD_ONLY_IN_MAIN",
          "A reply in the conversation can quote only a message shown there.",
        );
      }
    }

    if (!isNull(threadTitle)) {
      assert(
        !isNull(threadRootCap),
        "THREAD_TITLE_WITHOUT_THREAD",
        "Only a send in a thread can give the thread a title.",
      );
      const cleanThreadTitle = strTrim(threadTitle);
      assert(
        cleanThreadTitle.length > 0,
        "EMPTY_THREAD_TITLE",
        "A thread's title needs some text.",
      );
      if (!isNull(threadRootCap)) {
        const threadKey = roomId + ":" + capHandleId(threadRootCap);
        assert(
          !ThreadInfo.has(threadKey),
          "THREAD_ALREADY_TITLED",
          "This thread has a title already; rename it instead.",
        );
        ThreadInfo.set(threadKey, {
          threadKey,
          roomId,
          rootCap: threadRootCap,
          title: cleanThreadTitle,
        });
      }
    }

    let msgCap: CapHandle<"read" | "write"> = mintCap(
      expectedSpaceDid,
      "msg",
      "read",
    );
    if (!isNull(seedCap)) {
      msgCap = seedCap;
    }
    const msgId = capHandleId(msgCap);

    let shownIn = "main";
    if (!isNull(threadRootCap)) {
      shownIn = alsoToMain ? "both" : "thread";
    }

    const topicMentions = regexExtractAll(cleanBody, CHAT_TOP_MENTION_NFA);

    if (!isNull(quotesCap)) {
      const qCap = quotesCap;
      if (!isNull(threadRootCap)) {
        const tCap = threadRootCap;
        Messages.set(msgId, {
          msgId,
          roomId,
          roomCap: room.roomCap,
          msgCap,
          authorDid: callerDid,
          authorProfileId,
          authorProfileCap,
          body: cleanBody,
          sentAtNsec,
          editedAtNsec: null,
          quotesCap: qCap,
          threadRootCap: tCap,
          shownIn,
          topicMentions,
          attachmentsJson,
        });
      } else {
        Messages.set(msgId, {
          msgId,
          roomId,
          roomCap: room.roomCap,
          msgCap,
          authorDid: callerDid,
          authorProfileId,
          authorProfileCap,
          body: cleanBody,
          sentAtNsec,
          editedAtNsec: null,
          quotesCap: qCap,
          threadRootCap: null,
          shownIn,
          topicMentions,
          attachmentsJson,
        });
      }
    } else if (!isNull(threadRootCap)) {
      const tCap = threadRootCap;
      Messages.set(msgId, {
        msgId,
        roomId,
        roomCap: room.roomCap,
        msgCap,
        authorDid: callerDid,
        authorProfileId,
        authorProfileCap,
        body: cleanBody,
        sentAtNsec,
        editedAtNsec: null,
        quotesCap: null,
        threadRootCap: tCap,
        shownIn,
        topicMentions,
        attachmentsJson,
      });
    } else {
      Messages.set(msgId, {
        msgId,
        roomId,
        roomCap: room.roomCap,
        msgCap,
        authorDid: callerDid,
        authorProfileId,
        authorProfileCap,
        body: cleanBody,
        sentAtNsec,
        editedAtNsec: null,
        quotesCap: null,
        threadRootCap: null,
        shownIn,
        topicMentions,
        attachmentsJson,
      });
    }

    return msgId;
  },
);

/** Edits a live message (`ChatEditSurface` / `ChatEdit`) under `authored-by`. */
export const editMessage = defineHandler(
  "editMessage",
  {
    params: [
      { name: "roomId", kind: "utf8" },
      { name: "messageId", kind: "utf8" },
      { name: "newBody", kind: "utf8" },
      { name: "editedAtNsec", kind: "i64" },
    ],
    returnType: "utf8",
    maxFuel: 35_000,
    trustedSurface: {
      surfaceId: CHAT_EDIT_SURFACE,
      actionId: CHAT_EDIT_ACTION,
    },
    spaceAccessCheck: {
      memberRelation: RoomMembers,
      roomIdParam: "roomId",
      accessSlot: "accessLevel",
      minLevel: "WRITE",
    },
    authoredByTupleChecks: [{ relation: Messages, keyParam: "messageId" }],
  },
  ({ roomId, messageId, newBody, editedAtNsec }) => {
    assert(
      Messages.has(messageId),
      "MSG_NOT_FOUND",
      "That message isn't in this chat.",
    );
    const msg = Messages.get(messageId);
    assert(
      capHandleId(msg.roomCap) === roomId,
      "MSG_WRONG_ROOM",
      "That message isn't in this chat.",
    );
    assert(
      !isNull(msg.body),
      "MSG_DELETED",
      "That message was deleted.",
    );
    assert(
      !isNull(msg.authorProfileId) && !isNull(msg.authorProfileCap),
      "MSG_REMOVED",
      "That message was deleted.",
    );
    const cleanBody = strTrim(newBody);
    assert(
      cleanBody.length > 0,
      "EMPTY_MESSAGE",
      "A message needs some text.",
    );

    const profId = msg.authorProfileId;
    const profCap = msg.authorProfileCap;
    const topicMentions = regexExtractAll(cleanBody, CHAT_TOP_MENTION_NFA);

    if (!isNull(msg.quotesCap)) {
      const qCap = msg.quotesCap;
      if (!isNull(msg.threadRootCap)) {
        const tCap = msg.threadRootCap;
        Messages.set(messageId, {
          ...msg,
          authorProfileId: profId,
          authorProfileCap: profCap,
          body: cleanBody,
          editedAtNsec,
          quotesCap: qCap,
          threadRootCap: tCap,
          topicMentions,
        });
      } else {
        Messages.set(messageId, {
          ...msg,
          authorProfileId: profId,
          authorProfileCap: profCap,
          body: cleanBody,
          editedAtNsec,
          quotesCap: qCap,
          threadRootCap: null,
          topicMentions,
        });
      }
    } else if (!isNull(msg.threadRootCap)) {
      const tCap = msg.threadRootCap;
      Messages.set(messageId, {
        ...msg,
        authorProfileId: profId,
        authorProfileCap: profCap,
        body: cleanBody,
        editedAtNsec,
        quotesCap: null,
        threadRootCap: tCap,
        topicMentions,
      });
    } else {
      Messages.set(messageId, {
        ...msg,
        authorProfileId: profId,
        authorProfileCap: profCap,
        body: cleanBody,
        editedAtNsec,
        quotesCap: null,
        threadRootCap: null,
        topicMentions,
      });
    }

    return messageId;
  },
);

/** Soft-deletes a message (`ChatDeleteSurface` / `ChatDelete`) keeping author. */
export const deleteMessage = defineHandler(
  "deleteMessage",
  {
    params: [
      { name: "roomId", kind: "utf8" },
      { name: "messageId", kind: "utf8" },
      { name: "editedAtNsec", kind: "i64" },
    ],
    returnType: "utf8",
    maxFuel: 35_000,
    trustedSurface: {
      surfaceId: CHAT_DELETE_SURFACE,
      actionId: CHAT_DELETE_ACTION,
    },
    spaceAccessCheck: {
      memberRelation: RoomMembers,
      roomIdParam: "roomId",
      accessSlot: "accessLevel",
      minLevel: "WRITE",
    },
    authoredByTupleChecks: [{ relation: Messages, keyParam: "messageId" }],
  },
  ({ roomId, messageId, editedAtNsec }) => {
    assert(
      Messages.has(messageId),
      "MSG_NOT_FOUND",
      "That message isn't in this chat.",
    );
    const msg = Messages.get(messageId);
    assert(
      capHandleId(msg.roomCap) === roomId,
      "MSG_WRONG_ROOM",
      "That message isn't in this chat.",
    );
    assert(
      !isNull(msg.body),
      "MSG_DELETED",
      "That message was deleted.",
    );
    assert(
      !isNull(msg.authorProfileId) && !isNull(msg.authorProfileCap),
      "MSG_REMOVED",
      "That message was deleted.",
    );

    const profId = msg.authorProfileId;
    const profCap = msg.authorProfileCap;

    if (!isNull(msg.quotesCap)) {
      const qCap = msg.quotesCap;
      if (!isNull(msg.threadRootCap)) {
        const tCap = msg.threadRootCap;
        Messages.set(messageId, {
          ...msg,
          authorProfileId: profId,
          authorProfileCap: profCap,
          body: null,
          editedAtNsec,
          quotesCap: qCap,
          threadRootCap: tCap,
          attachmentsJson: "[]",
        });
      } else {
        Messages.set(messageId, {
          ...msg,
          authorProfileId: profId,
          authorProfileCap: profCap,
          body: null,
          editedAtNsec,
          quotesCap: qCap,
          threadRootCap: null,
          attachmentsJson: "[]",
        });
      }
    } else if (!isNull(msg.threadRootCap)) {
      const tCap = msg.threadRootCap;
      Messages.set(messageId, {
        ...msg,
        authorProfileId: profId,
        authorProfileCap: profCap,
        body: null,
        editedAtNsec,
        quotesCap: null,
        threadRootCap: tCap,
        attachmentsJson: "[]",
      });
    } else {
      Messages.set(messageId, {
        ...msg,
        authorProfileId: profId,
        authorProfileCap: profCap,
        body: null,
        editedAtNsec,
        quotesCap: null,
        threadRootCap: null,
        attachmentsJson: "[]",
      });
    }

    return messageId;
  },
);

/** Obliterates a message (`ChatObliterateSurface` / `ChatObliterate`) in `.wasm`. */
export const obliterateMessage = defineHandler(
  "obliterateMessage",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "roomId", kind: "utf8" },
      { name: "messageId", kind: "utf8" },
      { name: "editedAtNsec", kind: "i64" },
    ],
    returnType: "utf8",
    maxFuel: 35_000,
    trustedSurface: {
      surfaceId: CHAT_OBLITERATE_SURFACE,
      actionId: CHAT_OBLITERATE_ACTION,
    },
    spaceAccessCheck: {
      memberRelation: RoomMembers,
      roomIdParam: "roomId",
      accessSlot: "accessLevel",
      minLevel: "WRITE",
    },
  },
  ({ callerDid, roomId, messageId, editedAtNsec }) => {
    assert(Rooms.has(roomId), "ROOM_NOT_FOUND", "Room not found");
    const room = Rooms.get(roomId);
    const memberKey = roomId + "\u0000" + callerDid;
    assert(
      RoomMembers.has(memberKey),
      "NOT_A_MEMBER",
      "Only an owner of this chat can remove a message.",
    );
    const member = RoomMembers.get(memberKey);

    assert(
      Messages.has(messageId),
      "MSG_NOT_FOUND",
      "That message isn't in this chat.",
    );
    const msg = Messages.get(messageId);
    assert(
      capHandleId(msg.roomCap) === roomId,
      "MSG_WRONG_ROOM",
      "That message isn't in this chat.",
    );
    assert(
      !isNull(msg.authorProfileId),
      "ALREADY_OBLITERATED",
      "That message was already removed.",
    );

    if (room.kind === "direct") {
      assert(
        msg.authorDid === callerDid,
        "DIRECT_OBLITERATE_AUTHOR_ONLY",
        "Only its author can remove a message in this chat.",
      );
    } else {
      assert(
        member.accessLevel === "OWNER" && room.ownersMayObliterate,
        "GROUP_OBLITERATE_OWNER_ONLY",
        "Only an owner of this chat can remove a message.",
      );
    }

    if (!isNull(msg.quotesCap)) {
      const qCap = msg.quotesCap;
      if (!isNull(msg.threadRootCap)) {
        const tCap = msg.threadRootCap;
        Messages.set(messageId, {
          ...msg,
          authorProfileId: null,
          authorProfileCap: null,
          body: null,
          editedAtNsec,
          quotesCap: qCap,
          threadRootCap: tCap,
          attachmentsJson: "[]",
        });
      } else {
        Messages.set(messageId, {
          ...msg,
          authorProfileId: null,
          authorProfileCap: null,
          body: null,
          editedAtNsec,
          quotesCap: qCap,
          threadRootCap: null,
          attachmentsJson: "[]",
        });
      }
    } else if (!isNull(msg.threadRootCap)) {
      const tCap = msg.threadRootCap;
      Messages.set(messageId, {
        ...msg,
        authorProfileId: null,
        authorProfileCap: null,
        body: null,
        editedAtNsec,
        quotesCap: null,
        threadRootCap: tCap,
        attachmentsJson: "[]",
      });
    } else {
      Messages.set(messageId, {
        ...msg,
        authorProfileId: null,
        authorProfileCap: null,
        body: null,
        editedAtNsec,
        quotesCap: null,
        threadRootCap: null,
        attachmentsJson: "[]",
      });
    }

    return messageId;
  },
);

/** Adds a single-emoji stand-off reaction (`ChatReactSurface` / `ChatReact`). */
export const reactMessage = defineHandler(
  "reactMessage",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "roomId", kind: "utf8" },
      { name: "targetCap", kind: "cap_read" },
      { name: "emoji", kind: "utf8" },
      { name: "authorProfileId", kind: "utf8" },
      { name: "sentAtNsec", kind: "i64" },
      { name: "seedCap", kind: "cap_read", optional: true },
    ],
    returnType: "utf8",
    trustedSurface: {
      surfaceId: CHAT_REACT_SURFACE,
      actionId: CHAT_REACT_ACTION,
    },
    spaceAccessCheck: {
      memberRelation: RoomMembers,
      roomIdParam: "roomId",
      accessSlot: "accessLevel",
      minLevel: "WRITE",
    },
  },
  ({
    callerDid,
    roomId,
    targetCap,
    emoji,
    authorProfileId,
    sentAtNsec,
    seedCap,
  }) => {
    assert(
      isSingleEmoji(emoji),
      "INVALID_EMOJI",
      "A reaction is a single emoji.",
    );
    assert(Rooms.has(roomId), "ROOM_NOT_FOUND", "Room not found");
    const room = Rooms.get(roomId);
    assert(
      capTargetSpace(targetCap) === room.roomSpaceDid,
      "CROSS_SPACE_REACTION",
      "That message isn't in this chat.",
    );
    const targetMsgId = capHandleId(targetCap);
    assert(
      Messages.has(targetMsgId),
      "MSG_NOT_FOUND",
      "That message isn't in this chat.",
    );
    const targetMsg = Messages.get(targetMsgId);
    assert(
      capHandleId(targetMsg.roomCap) === roomId,
      "MSG_WRONG_ROOM",
      "That message isn't in this chat.",
    );
    assert(
      !isNull(targetMsg.body),
      "MSG_DELETED",
      "That message was deleted.",
    );

    let reactionCap: CapHandle<"read" | "write"> = mintCap(
      room.roomSpaceDid,
      "reaction",
      "read",
    );
    if (!isNull(seedCap)) {
      reactionCap = seedCap;
    }
    const reactionId = capHandleId(reactionCap);
    const payload = reactionId +
      REACTION_FIELD_SEP +
      emoji +
      REACTION_FIELD_SEP +
      callerDid +
      REACTION_FIELD_SEP +
      authorProfileId +
      REACTION_FIELD_SEP +
      i64ToUtf8(sentAtNsec);

    ReactionTargets.set(targetMsgId, {
      msgId: targetMsgId,
      msgCap: targetCap,
    });
    Reactions.set(reactionId, {
      reactionId,
      subjectCap: reactionCap,
      targetCap,
      roomSpaceDid: room.roomSpaceDid,
      emoji,
      authorProfileId,
      sentAtNsec,
      payload,
      issuerDid: callerDid,
    });
    return reactionId;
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
      { name: "reactionCap", kind: "cap_read", optional: true },
    ],
    returnType: "bool",
    trustedSurface: {
      surfaceId: CHAT_REACT_SURFACE,
      actionId: CHAT_UNREACT_ACTION,
    },
    spaceAccessCheck: {
      memberRelation: RoomMembers,
      roomIdParam: "roomId",
      accessSlot: "accessLevel",
      minLevel: "WRITE",
    },
    authoredByTupleChecks: [{ relation: Reactions, keyParam: "reactionId" }],
  },
  ({ callerDid, roomId, reactionId, reactionCap }) => {
    assert(Rooms.has(roomId), "ROOM_NOT_FOUND", "Room not found");
    const room = Rooms.get(roomId);
    if (!isNull(reactionCap)) {
      assert(
        capTargetSpace(reactionCap) === room.roomSpaceDid,
        "CROSS_SPACE_REACTION",
        "That reaction isn't in this chat.",
      );
    }
    assert(
      Reactions.has(reactionId),
      "REACTION_NOT_FOUND",
      "That reaction isn't in this chat.",
    );
    const rx = Reactions.get(reactionId);
    assert(
      rx.roomSpaceDid === room.roomSpaceDid,
      "REACTION_WRONG_ROOM",
      "That reaction isn't in this chat.",
    );
    assert(
      rx.issuerDid === callerDid,
      "REACTION_AUTHOR_ONLY",
      "Only the person who reacted can remove a reaction.",
    );
    Reactions.delete(reactionId);
    return true;
  },
);

/** Deletes a reaction statement during tombstone cleanup by its issuer. */
export const purgeReactionOnTombstone = defineHandler(
  "purgeReactionOnTombstone",
  {
    params: [{ name: "reactionId", kind: "utf8" }],
    returnType: "bool",
    authoredByTupleChecks: [{ relation: Reactions, keyParam: "reactionId" }],
  },
  ({ reactionId }) => {
    if (!Reactions.has(reactionId)) {
      return false;
    }
    Reactions.delete(reactionId);
    return true;
  },
);

/** Bounded `O(K)` room messages trailing window view (`K = 50`). */
export const roomMessagesWindow = defineView(
  "roomMessagesWindow",
  scan(Messages).topK("sentAtNsec", "desc", 50),
);

/** Stand-off `Reactions` view per target message evaluated in `DemandIvmEngine`. */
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

/** Owner-isolated per-user catalog view evaluated against `.uhot` `user_cur`. */
export const userCatalogView = defineView(
  "userCatalogView",
  scan(UserCatalog).topK("roomId", "asc", 200),
);

export default pattern(() => {
  const profileWish = wish({ query: "#profile" });

  return {
    [NAME]: "FabriChatRoom",
    [UI]: (
      <cf-theme>
        <cf-screen
          data-ui-pattern={CHAT_SEND_SURFACE}
          data-ui-event-integrity={CHAT_SEND_SURFACE}
          data-ui-action={CHAT_SEND_ACTION}
        >
          <cf-profile-badge $profile={profileWish.result} />
          <cf-button onClick={sendMessage()}>Send</cf-button>
          <section
            data-view={roomMessagesWindow ? "roomMessagesWindow" : ""}
          />
        </cf-screen>
        <cf-screen
          data-ui-pattern={CHAT_EDIT_SURFACE}
          data-ui-event-integrity={CHAT_EDIT_SURFACE}
          data-ui-action={CHAT_EDIT_ACTION}
        >
          <cf-button onClick={editMessage()}>Save Edit</cf-button>
        </cf-screen>
        <cf-screen
          data-ui-pattern={CHAT_DELETE_SURFACE}
          data-ui-event-integrity={CHAT_DELETE_SURFACE}
          data-ui-action={CHAT_DELETE_ACTION}
        >
          <cf-button onClick={deleteMessage()}>Delete</cf-button>
        </cf-screen>
        <cf-screen
          data-ui-pattern={CHAT_OBLITERATE_SURFACE}
          data-ui-event-integrity={CHAT_OBLITERATE_SURFACE}
          data-ui-action={CHAT_OBLITERATE_ACTION}
        >
          <cf-button onClick={obliterateMessage()}>Obliterate</cf-button>
        </cf-screen>
        <cf-screen
          data-ui-pattern={CHAT_REACT_SURFACE}
          data-ui-event-integrity={CHAT_REACT_SURFACE}
          data-ui-action={CHAT_REACT_ACTION}
        >
          <cf-button onClick={reactMessage()}>React</cf-button>
          <cf-button
            data-ui-action={CHAT_UNREACT_ACTION}
            onClick={unreactMessage()}
          >
            Unreact
          </cf-button>
          <section data-view={messageReactions ? "messageReactions" : ""} />
        </cf-screen>
        <cf-screen
          data-ui-pattern={CHAT_ADD_MEMBER_SURFACE}
          data-ui-event-integrity={CHAT_ADD_MEMBER_SURFACE}
          data-ui-action={CHAT_ADD_MEMBER_ACTION}
        >
          <cf-button onClick={addMember()}>Add Member</cf-button>
        </cf-screen>
        <cf-screen
          data-ui-pattern={CHAT_RETITLE_SURFACE}
          data-ui-event-integrity={CHAT_RETITLE_SURFACE}
          data-ui-action={CHAT_RETITLE_ACTION}
        >
          <cf-button onClick={retitleRoom()}>Rename Room</cf-button>
          <cf-button onClick={retitleThread()}>Rename Thread</cf-button>
        </cf-screen>
        <cf-screen
          data-ui-pattern={CHAT_START_SURFACE}
          data-ui-event-integrity={CHAT_START_SURFACE}
          data-ui-action={CHAT_START_ACTION}
        >
          <cf-button onClick={createRoom()}>Start Room</cf-button>
        </cf-screen>
      </cf-theme>
    ),
    roomMessagesWindow,
    messageReactions,
    userCatalogView,
  };
});
