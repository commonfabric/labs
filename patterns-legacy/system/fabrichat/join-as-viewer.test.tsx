/**
 * A FabriChat room's `joinAsViewer`, the join every social space's root
 * offers: a member whom the room's roster does not list, and whom `members`
 * therefore shows with no profile, sends it and is shown with their own, and
 * a second send changes nothing. Alice, the space's OWNER, joins under her
 * profile. Bob, at WRITE, has never joined, and sends it twice. Dave, whom
 * the access list leaves out, sends it too and is no member for it. This
 * test's storage does not enforce the access list, so Dave's write is not
 * refused here; what holds is that a roster entry makes no one a member.
 */
import {
  action,
  assert,
  currentPrincipal,
  equals,
  handler,
  multiUserTest,
  pattern,
  type RepresentsCurrentUser,
  TESTS,
  type TrustedActionWrite,
  Writable,
} from "commonfabric";
import type { ParticipantRoster } from "../loom/participants.tsx";
import type { SpaceMember } from "../social-space/member-set.ts";
import { type MessagesValue } from "./room-records.tsx";
import { FabriChatRoomCore } from "./room.tsx";
import type { ChatProfile } from "./schemas.tsx";

type RoomArg = Parameters<typeof FabriChatRoomCore>[0];

/** The reviewed surface and action a person writes their own profile from. */
const PROFILE_SURFACE = "FabriChatTestProfileSurface";
const PROFILE_ACTION = "FabriChatTestWriteProfile";

/** The gesture writing a profile takes. */
const profileGesture = { surface: PROFILE_SURFACE, action: PROFILE_ACTION };

/**
 * A person's own profile, labeled with the principal who wrote it, which only
 * `writeOwnProfile` writes, from its reviewed surface.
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

/** The room's records, which every participant's room shares. */
interface Records {
  messages: Writable<MessagesValue>;
  roster: Writable<ParticipantRoster>;
}

/** What every session receives from the setup. */
interface Setup {
  records: Records;

  /** Each person's principal, as their own run of a handler finds it. */
  aliceDid: Writable<string>;
  bobDid: Writable<string>;
  daveDid: Writable<string>;
}

export const setup = pattern(() => ({
  records: {
    messages: Writable.of<MessagesValue>([] as MessagesValue),
    roster: Writable.of<ParticipantRoster>({}),
  },
  aliceDid: Writable.of<string>(""),
  bobDid: Writable.of<string>(""),
  daveDid: Writable.of<string>(""),
}));

/** The member of `members` whose principal is `did`, if there is one. */
const memberOf = (
  members: readonly SpaceMember[] | undefined,
  did: string,
): SpaceMember | undefined =>
  members?.find((member) => member.principal === did);

// Joins under her profile, and once Dave has sent, reads the members.
export const alice = pattern<{ setup: Setup }>(({ setup }) => {
  const profile = Writable.of<OwnProfile>();
  const room = FabriChatRoomCore({
    myProfile: profile,
    about: { kind: "group" as const, title: "Team" },
    messages: setup.records.messages,
    roster: setup.records.roster,
  } as RoomArg);

  return {
    [TESTS]: [
      {
        action: writeOwnProfile({ profile, name: "Alice" }),
        event: {},
        trustedUi: profileGesture,
      },
      { action: action(() => setup.aliceDid.set(currentPrincipal() ?? "")) },
      { action: action(() => room.joinAsViewer.send()) },
      {
        assertion: assert(() =>
          room.participants?.length === 1 &&
          equals(room.participants[0], profile)
        ),
      },
      { label: "alice-joined" },
      { await: "dave-sent" },
      // Dave's send lists his profile, and makes him no member: the members
      // are Alice and Bob, each with their own one profile.
      { assertion: assert(() => room.participants?.length === 3) },
      {
        assertion: assert(() =>
          room.members?.length === 2 &&
          memberOf(room.members, setup.daveDid.get()) === undefined &&
          memberOf(room.members, setup.aliceDid.get())?.profiles.length ===
            1 &&
          memberOf(room.members, setup.bobDid.get())?.profiles.length === 1
        ),
      },
    ],
  };
});

// A member the roster does not list, who sends `joinAsViewer` twice.
export const bob = pattern<{ setup: Setup }>(({ setup }) => {
  const profile = Writable.of<OwnProfile>();
  const room = FabriChatRoomCore({
    myProfile: profile,
    about: { kind: "group" as const, title: "Team" },
    messages: setup.records.messages,
    roster: setup.records.roster,
  } as RoomArg);
  const join = action(() => room.joinAsViewer.send());

  return {
    [TESTS]: [
      {
        action: writeOwnProfile({ profile, name: "Bob" }),
        event: {},
        trustedUi: profileGesture,
      },
      { action: action(() => setup.bobDid.set(currentPrincipal() ?? "")) },
      { await: "alice-joined" },
      // A member with no profile of theirs on the roster.
      {
        assertion: assert(() =>
          memberOf(room.members, setup.bobDid.get())?.profiles.length === 0
        ),
      },
      { action: join },
      {
        assertion: assert(() => {
          const own = memberOf(room.members, setup.bobDid.get())?.profiles ??
            [];
          return own.length === 1 && equals(own[0], profile) &&
            room.participants?.length === 2;
        }),
      },
      // Sending again lists nothing more.
      { action: join },
      {
        assertion: assert(() =>
          room.participants?.length === 2 &&
          memberOf(room.members, setup.bobDid.get())?.profiles.length === 1
        ),
      },
      { label: "bob-joined" },
    ],
  };
});

// Left out of the access list, and sends `joinAsViewer` all the same.
export const dave = pattern<{ setup: Setup }>(({ setup }) => {
  const profile = Writable.of<OwnProfile>();
  const room = FabriChatRoomCore({
    myProfile: profile,
    about: { kind: "group" as const, title: "Team" },
    messages: setup.records.messages,
    roster: setup.records.roster,
  } as RoomArg);

  return {
    [TESTS]: [
      {
        action: writeOwnProfile({ profile, name: "Dave" }),
        event: {},
        trustedUi: profileGesture,
      },
      { action: action(() => setup.daveDid.set(currentPrincipal() ?? "")) },
      { await: "bob-joined" },
      { action: action(() => room.joinAsViewer.send()) },
      { assertion: assert(() => room.members === undefined) },
      { label: "dave-sent" },
    ],
  };
});

export default multiUserTest({
  setup,
  participants: {
    alice,
    bob,
    dave: { pattern: dave, access: "none" },
  },
});
