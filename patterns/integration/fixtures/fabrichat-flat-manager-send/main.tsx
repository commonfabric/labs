/** Exercises a room's flat command and observation bindings from Home. */

import { type Cell, pattern, wish } from "commonfabric";
import { type JoiningManager } from "../../../system/fabrichat/room-records.tsx";
import {
  type ChatRoomOutput,
  FabriChatRoomCore,
  type FabriChatRoomInput,
} from "../../../system/fabrichat/room.tsx";
import type {
  ChatContainer,
  ChatProfile,
} from "../../../system/fabrichat/schemas.tsx";

interface Input extends FabriChatRoomInput {
  profile: Cell<ChatProfile>;
  manager: JoiningManager;
}

export default pattern<Input, ChatRoomOutput>((input) => {
  // The space's root, found as `FabriChatRoom` finds it.
  const container = wish<Cell<ChatContainer>>({ query: "#default" });
  return FabriChatRoomCore({
    myProfile: input.profile,
    container: container.result,
    messages: input.messages,
    roster: input.participants,
    manager: input.manager,
  });
});
