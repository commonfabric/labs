/**
 * A FabriChat room in a Loom's space, which isn't its space's root: its
 * participants and members are the Loom's, and its own roster is neither
 * read nor written. The room's own roster holds a profile of the viewer's,
 * as one a room listed before it stopped keeping a roster of its own may;
 * the room lists neither that profile nor the member it belongs to under it.
 * Joining the room, as a host does (`joinAsViewer`) and as a manager does
 * (`addParticipant`), lists the profile on the Loom's roster, and the room's
 * own roster is left as it was.
 */
import {
  action,
  type AddIntegrity,
  assert,
  currentPrincipal,
  equals,
  handler,
  pattern,
  type RepresentsCurrentUser,
  TESTS,
  type TrustedActionWrite,
  Writable,
} from "commonfabric";
import Loom from "../loom/main.tsx";
import {
  addParticipant,
  type ParticipantRoster,
} from "../loom/participants.tsx";
import type { MessagesValue } from "./room-records.tsx";
import { FabriChatRoomCore } from "./room.tsx";
import type { ChatProfile } from "./schemas.tsx";

type RoomArg = Parameters<typeof FabriChatRoomCore>[0];

/** The reviewed surface and action the viewer writes their own profile from. */
const PROFILE_SURFACE = "FabriChatTestProfileSurface";
const PROFILE_ACTION = "FabriChatTestWriteProfile";

/** The gesture writing a profile takes. */
const profileGesture = { surface: PROFILE_SURFACE, action: PROFILE_ACTION };

/**
 * The viewer's own profile, labeled with the principal who wrote it, which
 * only `writeOwnProfile` writes, from its reviewed surface.
 */
type OwnProfile = RepresentsCurrentUser<
  TrustedActionWrite<
    ChatProfile,
    typeof writeOwnProfile,
    typeof PROFILE_ACTION,
    typeof PROFILE_SURFACE
  >
>;

/** What `writeOwnProfile` is bound to. */
interface ProfileWriteState {
  /** The profile to write. */
  profile: Writable<OwnProfile>;

  /** The name to write into it. */
  name: string;
}

/** Writes the acting person's own profile, under `name`. */
const writeOwnProfile = handler<unknown, ProfileWriteState>((
  _event,
  { profile, name },
) => {
  profile.set({ name } as OwnProfile);
});

/** A profile whose label names no principal. */
type UnclaimedProfile = AddIntegrity<
  ChatProfile,
  readonly ["fabrichat-test-profile"]
>;

/** Whether `list` holds exactly `expected`, in that order. */
const holds = (
  list: readonly object[] | undefined,
  expected: readonly object[],
): boolean =>
  (list ?? []).length === expected.length &&
  expected.every((entry, index) => equals(list?.[index], entry));

export default pattern(() => {
  const profile = Writable.of<OwnProfile>();
  const earlierProfile = Writable.of<OwnProfile>();
  const unclaimed = Writable.of<UnclaimedProfile>({ name: "Nobody" });
  const viewerDid = Writable.of<string>("");

  const loomRoster = Writable.of<ParticipantRoster>({});
  const loom = Loom({ participants: loomRoster });
  const ownRoster = Writable.of<ParticipantRoster>({});
  const room = FabriChatRoomCore({
    myProfile: profile,
    container: loom,
    messages: Writable.of<MessagesValue>([] as MessagesValue),
    roster: ownRoster,
  } as RoomArg);
  // The room's own roster's writer, standing in for a join the room recorded
  // there itself.
  const listOwn = addParticipant({ roster: ownRoster });

  return {
    [TESTS]: [
      {
        action: writeOwnProfile({ profile, name: "Alice" }),
        event: {},
        trustedUi: profileGesture,
      },
      {
        action: writeOwnProfile({
          profile: earlierProfile,
          name: "Alice, earlier",
        }),
        event: {},
        trustedUi: profileGesture,
      },
      { action: action(() => viewerDid.set(currentPrincipal() ?? "")) },
      { action: action(() => listOwn.send({ profile: earlierProfile })) },
      // The room's own roster lists the earlier profile, and the room lists
      // no one: the Loom lists no one yet.
      {
        assertion: assert(() =>
          holds(ownRoster.get().items, [earlierProfile]) &&
          (room.participants ?? []).length === 0 &&
          (loom.participants ?? []).length === 0
        ),
      },
      // The viewer is the space's one member, with no profile of theirs
      // listed: the earlier profile, on the room's own roster alone, is not.
      {
        assertion: assert(() =>
          room.members?.length === 1 &&
          room.members[0].principal === viewerDid.get() &&
          room.members[0].profiles.length === 0
        ),
      },
      // Joining as a host does lists the viewer's profile on the Loom's
      // roster, which the room lists, and leaves the room's own as it was.
      { action: room.joinAsViewer, event: {} },
      {
        assertion: assert(() =>
          holds(loomRoster.get().items, [profile]) &&
          holds(loom.participants, [profile]) &&
          holds(room.participants, [profile]) &&
          holds(ownRoster.get().items, [earlierProfile])
        ),
      },
      // The viewer's member entry holds the profile the Loom lists, and not
      // the earlier one, just as the Loom's own does.
      {
        assertion: assert(() =>
          room.members?.length === 1 &&
          holds(room.members[0].profiles, [profile]) &&
          loom.members?.length === 1 &&
          holds(loom.members[0].profiles, [profile])
        ),
      },
      // An add, as a manager sends one, lands on the Loom's roster as well.
      {
        action: action(() => room.addParticipant.send({ profile: unclaimed })),
      },
      {
        assertion: assert(() =>
          holds(loomRoster.get().items, [profile, unclaimed]) &&
          holds(room.participants, [profile, unclaimed]) &&
          holds(ownRoster.get().items, [earlierProfile])
        ),
      },
    ],
  };
});
