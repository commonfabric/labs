/** A social space's room, bound to a viewer's private Home catalog. */
import { type Cell, handler, pattern, wish } from "commonfabric";
import { type JoinRoomRequest } from "../../../system/fabrichat/room-records.tsx";
import {
  type ChatRoomOutput,
  FabriChatRoomCore,
  type FabriChatRoomInput,
} from "../../../system/fabrichat/room.tsx";
import type {
  ChatContainer,
  ChatProfile,
} from "../../../system/fabrichat/schemas.tsx";
import type { SharedSpaceCatalogStorage } from "../../../system/shared-space/shared-space-catalog.ts";

/** The room's records and the viewer's Home bindings. */
interface Input extends FabriChatRoomInput {
  /** The viewer's public profile. */
  profile: Cell<ChatProfile>;

  /** The catalog supplied by the viewer's private Home. */
  catalog: SharedSpaceCatalogStorage;
}

/** A join endpoint for a manager whose only test role is its catalog. */
const join = handler<JoinRoomRequest, Record<PropertyKey, never>>(() => {});

export default pattern<Input, ChatRoomOutput>((input) => {
  const manager = {
    joinRoom: join({}),
    // The producer carries private data outside the room's narrow manager
    // contract. Keeping it here tests that room writes never load that data.
    sharedSpaceCatalog: input.catalog,
  };
  // The space's root, found as `FabriChatRoom` finds it.
  const container = wish<Cell<ChatContainer>>({ query: "#default" });
  return FabriChatRoomCore({
    myProfile: input.profile,
    container: container.result,
    messages: input.messages,
    roster: input.participants,
    manager,
  });
});
