/**
 * Starting a chat is the person's reviewed act: a start that creates a room
 * commits only from a `ChatStart` on `ChatStartSurface`, since the room's
 * `about` record names that action as its writer's. A start sent without it,
 * or from another surface, creates no room, and its run commits nothing, so no
 * outcome is recorded either. Alice starts the chats, and the direct ones name
 * Bob by the profile he writes here, whose label names him, as a Fabric
 * profile's does. A refused run logs its refusal, which is why console warnings
 * are allowed.
 */
import {
  action,
  type AddIntegrity,
  assert,
  type Cell,
  equals,
  multiUserTest,
  pattern,
  TESTS,
  Writable,
} from "commonfabric";
import type { SharedSpaceCatalogStorage } from "../shared-space/shared-space-catalog.ts";
import { FabriChatManagerCore } from "./manager.tsx";
import {
  introduce,
  type MaybeDID,
  namesProfile,
  profileGesture,
  type ProfileHolder,
  profileOf,
  testRoomProfile,
} from "./room-test-fixture.ts";
import {
  CHAT_SEND_ACTION,
  CHAT_SEND_SURFACE,
  CHAT_START_ACTION,
  CHAT_START_SURFACE,
  type ChatIndexEntry,
  type ChatManagerNotice,
  type ChatProfile,
  type ChatRequestOutcome,
  type ChatRoomLink,
  type ProfileCell,
} from "./schemas.tsx";

type ManagerArg = Parameters<typeof FabriChatManagerCore>[0];

/** An empty shared-space catalog, as a manager lists its rooms from. */
const emptyCatalog = () =>
  Writable.of<SharedSpaceCatalogStorage>({ entries: {}, offers: {} });

// A stand-in for this user's `#profile`, labeled, as a Fabric profile is,
// because a room's participants link only a document that carries a label.
type TestProfile = AddIntegrity<
  ChatProfile,
  readonly ["fabrichat-test-profile"]
>;

/** What every session receives from the setup. */
interface Setup {
  /** Bob's principal, as his own run of a handler finds it. */
  bobDid: Writable<MaybeDID>;

  /** Bob's own profile, once he has written it. */
  bobProfile: Writable<ProfileHolder>;
}

export const setup = pattern(() => ({
  bobDid: Writable.of<MaybeDID>(""),
  bobProfile: Writable.of<ProfileHolder>({}),
}));

const startGesture = { surface: CHAT_START_SURFACE, action: CHAT_START_ACTION };
const sendGesture = { surface: CHAT_SEND_SURFACE, action: CHAT_SEND_ACTION };

const statusOf = (
  requests: Cell<Record<string, ChatRequestOutcome>>,
  id: string,
): string => requests.get()?.[id]?.status ?? "none";

/** A room, as the test reads it: a link, and its participants. */
type HeldRoom = ChatRoomLink & { participants?: ProfileCell[] };

// Starts chats with and without the gesture that admits one.
export const alice = pattern<{ setup: Setup }>(({ setup }) => {
  const requests = Writable.of<Record<string, ChatRequestOutcome>>({});
  const notices = Writable.of<ChatManagerNotice[]>([]);
  const profile = Writable.of<TestProfile>({ name: "Tester" });
  const catalog = emptyCatalog();
  const direct = Writable.of<Record<string, ChatIndexEntry>>({});
  const manager = FabriChatManagerCore({
    sessionProfile: profile,
    sharedSpaceCatalog: catalog,
    direct,
    requests,
    outgoingNotices: notices,
  } as ManagerArg);
  const bobProfile = profileOf(setup.bobProfile.key("profile"));
  const held = Writable.of<{ room?: Cell<HeldRoom> }>({});
  const action_hold = action(() =>
    held.key("room").set(
      requests.key("d-2").key("entry").key("room").resolveAsCell(),
    )
  );

  return {
    [TESTS]: [
      { await: "bob-ready" },
      // Without a gesture.
      {
        action: manager.openDirect,
        event: {
          requestId: "d-1",
          counterpart: setup.bobDid,
          profile: bobProfile,
        },
      },
      {
        action: manager.createGroup,
        event: { requestId: "g-1", title: "Team", members: [] },
      },
      // From another reviewed surface.
      {
        action: manager.createGroup,
        event: { requestId: "g-2", title: "Team", members: [] },
        trustedUi: sendGesture,
      },
      {
        assertion: assert(() =>
          manager.rooms.length === 0 && notices.get().length === 0 &&
          Object.keys(direct.get()).length === 0 &&
          Object.keys(catalog.get().entries).length === 0 &&
          statusOf(requests, "d-1") === "none" &&
          statusOf(requests, "g-1") === "none" &&
          statusOf(requests, "g-2") === "none"
        ),
      },
      // From its own.
      {
        action: manager.openDirect,
        event: {
          requestId: "d-2",
          counterpart: setup.bobDid,
          profile: bobProfile,
        },
        trustedUi: startGesture,
      },
      {
        action: manager.createGroup,
        event: { requestId: "g-3", title: "Team", members: [] },
        trustedUi: startGesture,
      },
      {
        assertion: assert(() =>
          manager.rooms.length === 2 &&
          statusOf(requests, "d-2") === "done" &&
          statusOf(requests, "g-3") === "done"
        ),
      },
      // The direct room names Bob by his profile, and telling him of it, which
      // follows its creation, lists him among its participants beside Alice,
      // and queues no notice.
      { action: action_hold },
      {
        assertion: assert(() => {
          const participants = held.key("room").get()?.get()?.participants ??
            [];
          return namesProfile(
            direct.get()[setup.bobDid.get()],
            setup.bobProfile,
          ) &&
            participants.length === 2 &&
            participants.some((known) => equals(known, bobProfile)) &&
            participants.some((known) => equals(known, profile)) &&
            notices.get().length === 0;
        }),
      },
    ],
    allowConsoleWarnings: true,
    // With server execution on, each refused start is a served run that
    // failed, which the runner reports as a runtime error
    // (`docs/development/TESTING.md`, "The ON topology in one process"); with
    // it off, the refusal is logged as a warning. What says each start was
    // refused, in either posture, is the assertions above.
    allowRuntimeErrors: true,
  };
});

// Writes his profile, and hands it over with his principal.
export const bob = pattern<{ setup: Setup }>(({ setup }) => {
  const own = testRoomProfile({});
  const action_hand_profile = action(() =>
    setup.bobProfile.key("profile").set(profileOf(own.profile))
  );

  return {
    [TESTS]: [
      { action: own.initialize, event: {}, trustedUi: profileGesture },
      { action: introduce({ me: setup.bobDid }), event: {} },
      { action: action_hand_profile },
      { label: "bob-ready" },
    ],
  };
});

export default multiUserTest({ setup, participants: { alice, bob } });
