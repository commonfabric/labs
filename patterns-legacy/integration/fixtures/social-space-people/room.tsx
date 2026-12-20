import {
  type Cell,
  computed,
  equalsKey,
  handler,
  joinSpaceMembers,
  NAME,
  pattern,
  type PerUser,
  profileOwnerOf,
  type SpaceMemberOf,
  spaceMembers,
  UI,
  type VNode,
  Writable,
} from "commonfabric";

interface SocialRoomOutput {
  [NAME]: string;
  [UI]: VNode;
  participants: Cell<unknown>[];
  members?: PerUser<SpaceMemberOf<Cell<unknown>>[]>;
  addParticipant: unknown;
}

/** Adds a profile to the roster, once. */
const addParticipant = handler<
  { profile: Cell<unknown> },
  { participants: Writable<Cell<unknown>[]> }
>(({ profile }, { participants }) => {
  participants.addUnique(profile.resolveAsCell());
});

/**
 * A stand-in for a social space's root: a roster that `addParticipant` adds
 * each profile to once, and the members the space's access list and the
 * roster make, derived for each reader, as a room's root derives them.
 */
export default pattern<void, SocialRoomOutput>(() => {
  const participants = new Writable<Cell<unknown>[]>([]).for("participants");
  const members = computed(
    (): PerUser<SpaceMemberOf<Cell<unknown>>[]> | undefined =>
      joinSpaceMembers(
        participants.get(),
        spaceMembers(participants),
        profileOwnerOf,
        equalsKey,
      ),
  );
  return {
    [NAME]: "Social Room",
    [UI]: (
      <cf-screen>
        <div id="social-room-marker">social room</div>
      </cf-screen>
    ),
    participants,
    members,
    addParticipant: addParticipant({ participants }),
  };
});
