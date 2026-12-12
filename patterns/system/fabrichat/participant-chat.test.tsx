/**
 * Starting a direct chat from a FabriChat room's members. A member other than
 * the viewer, who has a profile, offers a chat, and starting one asks the
 * viewer's manager for a direct room with that member's principal. A member
 * whose profile points at no inbox is sent nothing, and, named by their
 * profile, gets no notice. Each person writes their own profile here, so its
 * label names them, as a Fabric profile's does.
 */
import {
  action,
  type AddIntegrity,
  assert,
  type Cell,
  computed,
  currentPrincipal,
  equals,
  handler,
  isWellFormedDID,
  multiUserTest,
  pattern,
  principalOf,
  type RepresentsCurrentUser,
  type SpaceGrantLevel,
  type SpaceMemberOf,
  TESTS,
  type TrustedActionWrite,
  UI,
  Writable,
} from "commonfabric";
import type { SharedSpaceCatalogStorage } from "../shared-space/shared-space-catalog.ts";
import { shortDid } from "../social-space/short-did.ts";
import {
  findElement,
  findNodeById,
  findNodeByProp,
  propValue,
  readValue,
} from "../../tools/test-support/vnode-helpers.ts";
import { FabriChatManagerCore } from "./manager.tsx";
import { type MessagesValue } from "./room-records.tsx";
import { FabriChatRoomCore, MemberChip } from "./room.tsx";
import {
  CHAT_SEND_ACTION,
  CHAT_SEND_SURFACE,
  CHAT_START_ACTION,
  CHAT_START_SURFACE,
  type ChatIndexEntry,
  type ChatManagerNotice,
  type ChatProfile,
  type ChatRequestOutcome,
} from "./schemas.tsx";

type RoomArg = Parameters<typeof FabriChatRoomCore>[0];
type ManagerArg = Parameters<typeof FabriChatManagerCore>[0];

/** An empty shared-space catalog, as a manager lists its rooms from. */
const emptyCatalog = () =>
  Writable.of<SharedSpaceCatalogStorage>({ entries: {}, offers: {} });
type ChipArg = Parameters<typeof MemberChip>[0];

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

/** A profile whose label names no principal. */
type UnclaimedProfile = AddIntegrity<
  ChatProfile,
  readonly ["fabrichat-test-profile"]
>;

const sendGesture = { surface: CHAT_SEND_SURFACE, action: CHAT_SEND_ACTION };
const startGesture = { surface: CHAT_START_SURFACE, action: CHAT_START_ACTION };

const typed = (text: string) => ({ type: "click", target: { value: text } });

/**
 * The member `did` names, as the room's `members` lists them, once `did` is
 * recorded.
 */
const memberNamed = (
  did: string,
  level: SpaceGrantLevel,
  profiles: Cell<unknown>[],
): SpaceMemberOf<Cell<unknown>> | undefined =>
  isWellFormedDID(did) ? { principal: did, level, profiles } : undefined;

// How a chip shows its chat control.
const chatDisplay = (chip: unknown): unknown =>
  readValue(
    (propValue(
      findNodeByProp(chip, "data-ui-pattern", CHAT_START_SURFACE),
      "style",
    ) as { display?: unknown })?.display,
  );

// The profile a chip's chat control names to the manager it sends its click
// to, bound as the control's `name`.
const chatNamed = (chip: unknown): object | undefined => {
  const named = propValue(
    findNodeByProp(chip, "data-ui-action", CHAT_START_ACTION),
    "$name",
  );
  return typeof named === "object" && named !== null ? named : undefined;
};

// The stream a chip's chat control sends its click to.
const chatTarget = (chip: unknown): object | undefined => {
  const target = propValue(
    findNodeByProp(chip, "data-ui-action", CHAT_START_ACTION),
    "onClick",
  );
  return typeof target === "object" && target !== null ? target : undefined;
};

// How a manager shows its user's chat address, and the address it offers to
// copy.
const addressShown = (root: unknown): string => {
  const shown = findNodeById(root, "fabrichat-my-address");
  return `${
    readValue((propValue(shown, "style") as { display?: unknown })?.display)
  }:${propValue(findElement(shown, "cf-copy-button"), "text")}`;
};

/** The room's records, which every participant's room shares. */
interface Records {
  messages: Writable<MessagesValue>;
}

/** What every session receives from the setup. */
interface Setup {
  records: Records;

  /** Alice's principal, as her own run of a handler finds it. */
  aliceDid: Writable<string>;
}

export const setup = pattern(() => ({
  records: {
    messages: Writable.of<MessagesValue>([] as MessagesValue),
  },
  aliceDid: Writable.of<string>(""),
}));

// Writes her profile, notes her principal, and sends a message, through which
// Bob reaches her profile.
export const alice = pattern<{ setup: Setup }>(({ setup }) => {
  const profile = Writable.of<OwnProfile>();
  const writeProfile = writeOwnProfile({ profile, name: "Alice" });
  const action_note_principal = action(() =>
    setup.aliceDid.set(currentPrincipal() ?? "")
  );
  const room = FabriChatRoomCore({
    myProfile: profile,
    about: { kind: "group" as const },
    messages: setup.records.messages,
  } as RoomArg);

  return {
    [TESTS]: [
      { action: writeProfile, event: {}, trustedUi: profileGesture },
      { action: action_note_principal },
      {
        action: room.composerSend,
        event: typed("Hello from Alice"),
        trustedUi: sendGesture,
      },
      { label: "alice-sent" },
      { await: "bob-done" },
    ],
  };
});

// Has a manager, and finds a chat offered with Alice alone.
export const bob = pattern<{ setup: Setup }>(({ setup }) => {
  const profile = Writable.of<OwnProfile>();
  const writeProfile = writeOwnProfile({ profile, name: "Bob" });
  const requests = Writable.of<Record<string, ChatRequestOutcome>>({});
  const bobDid = Writable.of<string>("");
  const action_note_principal = action(() =>
    bobDid.set(currentPrincipal() ?? "")
  );
  const notices = Writable.of<ChatManagerNotice[]>([]);
  const manager = FabriChatManagerCore({
    myProfile: profile,
    sessionProfile: profile,
    sharedSpaceCatalog: emptyCatalog(),
    direct: Writable.of<Record<string, ChatIndexEntry>>({}),
    requests,
    outgoingNotices: notices,
  } as ManagerArg);
  const chipFor = {
    myProfile: profile,
    startDirect: manager.openDirect,
  };
  // Alice's profile, reached through her message.
  const aliceProfile = setup.records.messages.key(0).key("authorProfile");
  // Each member as the room's `members` lists them: Alice with her profile,
  // Bob with his own, and Alice again with none of hers on the roster.
  const aliceChip = MemberChip({
    member: computed(() =>
      memberNamed(setup.aliceDid.get(), "WRITE", [aliceProfile])
    ),
    ...chipFor,
  } as ChipArg);
  const ownChip = MemberChip({
    member: computed(() => memberNamed(bobDid.get(), "OWNER", [profile])),
    ...chipFor,
  } as ChipArg);
  // Alice's chip, to a viewer whose profile is no one's.
  const unclaimedViewerChip = MemberChip({
    member: computed(() =>
      memberNamed(setup.aliceDid.get(), "WRITE", [aliceProfile])
    ),
    myProfile: Writable.of<UnclaimedProfile>({ name: "Nobody" }),
    startDirect: manager.openDirect,
  } as ChipArg);
  const profilelessChip = MemberChip({
    member: computed(() => memberNamed(setup.aliceDid.get(), "WRITE", [])),
    ...chipFor,
  } as ChipArg);

  return {
    [TESTS]: [
      { action: writeProfile, event: {}, trustedUi: profileGesture },
      { action: action_note_principal },
      // Bob's manager offers his chat address, which his profile attests, to
      // read and to copy.
      {
        assertion: assert(() =>
          bobDid.get() !== "" &&
          addressShown(manager[UI]) === `block:${bobDid.get()}`
        ),
      },
      { await: "alice-sent" },
      // Alice's message names her as its author.
      {
        assertion: assert(() =>
          setup.aliceDid.get() !== "" &&
          principalOf(setup.records.messages.key(0), "authored-by") ===
            setup.aliceDid.get()
        ),
      },
      {
        assertion: assert(() =>
          chatDisplay(aliceChip[UI]) === "inline-flex" &&
          chatDisplay(ownChip[UI]) === "none"
        ),
      },
      // A viewer whose profile is no one's can't be told from any member,
      // so is offered no chat with anyone.
      {
        assertion: assert(() =>
          chatNamed(unclaimedViewerChip[UI]) !== undefined &&
          chatDisplay(unclaimedViewerChip[UI]) === "none"
        ),
      },
      // A member with no profile is shown by their principal, and offers no
      // chat: the manager is told whom to chat with by a profile.
      {
        assertion: assert(() =>
          setup.aliceDid.get() !== "" &&
          propValue(
              findElement(profilelessChip[UI], "cf-profile-badge"),
              "fallbackName",
            ) === shortDid(setup.aliceDid.get()) &&
          findNodeByProp(
              profilelessChip[UI],
              "data-ui-pattern",
              CHAT_START_SURFACE,
            ) === undefined
        ),
      },
      // Alice's chip names her by her profile, and its click is the viewer's
      // reviewed start, sent to the manager itself.
      {
        assertion: assert(() =>
          equals(chatNamed(aliceChip[UI]), aliceProfile) &&
          equals(chatTarget(aliceChip[UI]), manager.openDirect)
        ),
      },
      // The click names her profile as its target's `name`, from which the
      // manager reads whom it names.
      {
        action: manager.openDirect,
        event: { type: "click", target: { name: aliceProfile } },
        trustedUi: startGesture,
      },
      {
        assertion: assert(() =>
          manager.rooms.length === 1 && manager.rooms[0]?.kind === "direct" &&
          manager.rooms[0]?.counterpart === setup.aliceDid.get() &&
          setup.aliceDid.get() !== ""
        ),
      },
      // Her profile points at no inbox, so the room is sent nowhere, and,
      // since the start named her profile, no notice is queued for her.
      {
        assertion: assert(() =>
          manager.rooms.length === 1 && notices.get().length === 0
        ),
      },
      // A chip an older room rendered names her by principal instead, and
      // finds the same room.
      {
        action: manager.openDirect,
        event: {
          requestId: "older-chip",
          type: "click",
          target: { dataset: { counterpart: setup.aliceDid } },
        },
        trustedUi: startGesture,
      },
      {
        assertion: assert(() =>
          requests.get()["older-chip"]?.status === "done" &&
          manager.rooms.length === 1
        ),
      },
      { label: "bob-done" },
    ],
  };
});

export default multiUserTest({ setup, participants: { alice, bob } });
