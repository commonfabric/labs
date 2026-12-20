// PATTERN TIER: fixture — scaffolding that pins a bug or drives the
// runtime. Do not copy from this file. Tiers: patterns/index.md
/**
 * Shared protected storage, attested profiles, and ways for one participant
 * to hand theirs to another, for FabriChat tests.
 */

import {
  type Cell,
  currentPrincipal,
  type DID,
  handler,
  pattern,
  type RepresentsCurrentUser,
  type TrustedActionWrite,
  Writable,
} from "commonfabric";
import type { SentMessage } from "./room-records.tsx";
import type {
  ChatIndexEntry,
  ChatManagerProfile,
  ChatProfile,
} from "./schemas.tsx";

/** Fresh protected records shared by the viewers of one test room. */
export const testRoomStorage = pattern(() => {
  return {
    messages: Writable.of<SentMessage[]>([]),
  };
});

/** A profile whose label names the actor who initializes it. */
type OwnProfile = RepresentsCurrentUser<
  TrustedActionWrite<
    ChatProfile,
    typeof writeProfile,
    "ChatTestProfile",
    "ChatTestProfileSurface"
  >
>;

/** The profile initialized by the authenticated test participant. */
interface ProfileState {
  /** The actor's own profile. */
  profile: Writable<OwnProfile>;
}

/** Attests the profile used to display the authenticated sender's controls. */
const writeProfile = handler<void, ProfileState>(
  (_, { profile }) => {
    profile.set({ name: "Alice" } as OwnProfile);
  },
);

/** The reviewed gesture that initializes a test profile. */
export const profileGesture = {
  surface: "ChatTestProfileSurface",
  action: "ChatTestProfile",
};

/** A fresh profile and the gesture stream that attests its owner. */
export const testRoomProfile = pattern(() => {
  const profile = new Writable<OwnProfile>();
  return { profile, initialize: writeProfile({ profile }) };
});

/** A DID a participant has written, or `""` before it has. */
export type MaybeDID = DID | "";

/** What `introduce` is bound to. */
interface IntroduceState {
  /** Where the actor's principal goes. */
  me: Writable<MaybeDID>;
}

/** Records the actor's principal in `me`. */
export const introduce = handler<unknown, IntroduceState>(
  (_event, { me }) => {
    me.set(currentPrincipal() ?? "");
  },
);

/** A record linking a person's profile, once they have written it. */
export type ProfileHolder = { profile?: Cell<ChatManagerProfile> };

/** A person's own profile, as the profile an event names. */
export function profileOf(profile: unknown): Cell<ChatManagerProfile>;
export function profileOf(profile: unknown): unknown {
  return profile;
}

/**
 * Whether `entry` names the profile `holder` links, by the profile's own
 * link, not by a link that reaches it through `holder`.
 */
export const namesProfile = (
  entry: ChatIndexEntry | undefined,
  holder: Cell<ProfileHolder>,
): boolean => {
  const profile = holder.key("profile").resolveAsCell();
  return entry?.counterpartProfile !== undefined &&
    Writable.equalLinks(entry.counterpartProfile, profile);
};
