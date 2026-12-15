/**
 * Whether a FabriChat room's reader may offer its space to someone: an OWNER
 * of a group room the manager created in a space of its own, and no reader of
 * a direct room or of a space's own chat. A room offers no control of its own
 * that admits anyone: a room's space is offered through the space itself.
 */
import { assert, pattern, TESTS, UI, VIEWS, Writable } from "commonfabric";
import { findNodeById } from "../../tools/test-support/vnode-helpers.ts";
import { type MessagesValue } from "./room-records.tsx";
import { FabriChatRoomCore } from "./room.tsx";
import { type ChatProfile } from "./schemas.tsx";

type RoomArg = Parameters<typeof FabriChatRoomCore>[0];

/** A room's records, every one empty. */
const emptyRecords = () => ({
  messages: Writable.of<MessagesValue>([] as MessagesValue),
});

export default pattern(() => {
  const profile = Writable.of<ChatProfile>({ name: "Alice" });
  // A room a manager created, which says what it is.
  const ownRoom = FabriChatRoomCore({
    myProfile: profile,
    about: { kind: "group" as const, title: "Team" },
    ...emptyRecords(),
  } as RoomArg);
  // A direct room a manager created, which keeps its two members.
  const directRoom = FabriChatRoomCore({
    myProfile: profile,
    about: { kind: "direct" as const },
    ...emptyRecords(),
  } as RoomArg);
  // A space's own chat, which has no `about`.
  const sharedRoom = FabriChatRoomCore({
    myProfile: profile,
    ...emptyRecords(),
  } as RoomArg);

  return {
    [TESTS]: [
      // The viewer is an OWNER of the test's space, so a group room in a
      // space of its own says they may offer it, and neither a direct room nor
      // a space's own chat does, read as a client that draws natively reads
      // them, through the room's views.
      {
        assertion: assert(() =>
          ownRoom[VIEWS].room.canAdd === true &&
          directRoom[VIEWS].room.canAdd === false &&
          sharedRoom[VIEWS].room.canAdd === false
        ),
      },
      // The room offers no add of its own, in its views or its rendering.
      {
        assertion: assert(() =>
          !("addMember" in ownRoom[VIEWS].room) &&
          !("addRequests" in ownRoom[VIEWS].room) &&
          findNodeById(ownRoom[UI], "fabrichat-add-member") === undefined
        ),
      },
    ],
  };
});
