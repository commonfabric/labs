/**
 * Joining a social space the user was let into by an invitation, or visits
 * with Home not listing it: the host has Home register the space under its
 * kind, has Home's chat manager accept a room it newly registers, and adds
 * the profile the user joins with to the space's roster, as the share intake
 * (`share-intake.ts`) does for a space offered to the user and its sender
 * does when offering it. An invitation, like a visit, has no sender to write
 * the roster, so the join writes it. A visit to a space Home lists already
 * lists the user on its roster where none of their profiles is there.
 * `docs/features/private-inbox.md` describes the whole arrangement.
 */

import type { DID } from "@commonfabric/identity";
import {
  areLinksSame,
  type Cell,
  isCell,
  loadProfileCandidates,
  normalizeSpaceHost,
  orderProfileCandidates,
  type Runtime,
} from "@commonfabric/runner";
import { isObjectNotArray } from "@commonfabric/js-values/types";
import { callVerb, type VerbCallSettled } from "../verb-call.ts";
import {
  type JoinVisitDecision,
  joinVisitedRoomOf,
} from "./join-visited-room.ts";
import { acceptRoom, ADMITTED_SPACE_KINDS } from "./share-intake.ts";
import {
  CHAT_ROOM_SPACE_KIND,
  LOOM_SPACE_KIND,
  type SpaceRefusal,
  vetSpace,
  vetWritableSpaceRoot,
} from "./space-vetting.ts";

/**
 * What came of a join, as {@link joinSocialSpaceOf} takes its steps:
 *
 * - `not-social`: the invitation names a kind the share intake does not
 *   admit, so nothing was registered;
 * - a {@link SpaceRefusal} vetting gave the space as a space of that kind, so
 *   nothing was registered;
 * - `registration-failed`: Home's `registerSharedSpace` was not sent, its
 *   handling failed, or its outcome was withheld from this runtime, so that
 *   whether it committed is not known, with what went wrong;
 * - `registered` or `existing`: Home's catalog holds the space, newly or
 *   already, as `registerSharedSpace` returned, or `sent` where its handling
 *   settled and its result is not readable here yet, as a served run's may
 *   not be when the call returns;
 * - `conflict`, as `registerSharedSpace` returned: with a `registration`
 *   when the conflict was over the profile joined with and Home registered
 *   the space all the same, newly or already, as `registration` says, and
 *   without one when Home wrote nothing, leaving whatever its catalog held
 *   already, such as an entry for the space under another host or kind, as
 *   it was;
 *
 * and, beside a registration, whether the profile joined with is on the
 * space's roster, found there or added by the join, which is `false` with no
 * profile to add, and, for a room the join has Home's chat manager accept,
 * what came of that.
 */
export type SocialSpaceJoin =
  | { decision: "not-social" | SpaceRefusal }
  | { decision: "registration-failed"; detail: string }
  | {
    decision: "registered" | "existing" | "conflict" | "sent";
    registration?: "registered" | "existing";
    listed: boolean;
    accept?: RoomAcceptance;
  };

/**
 * What came of a join's having Home's chat manager accept a room: `sent`
 * when the room was sent to its `accept`, and `missing` when Home's chat
 * manager has no `accept`, so that the room is registered and the person's
 * chats do not list it.
 */
export type RoomAcceptance = "sent" | "missing";

/**
 * What came of listing a profile on a social space's roster, as
 * {@link listProfileIn} does: `found` where the participants the space's root
 * offers list one of the user's own profiles already, so that nothing was sent
 * and nothing written; `added` where the root's `addParticipant` was sent the
 * profile and its handling settled; and `failed` where it did not settle.
 */
export type ProfileListing = "found" | "added" | "failed";

/**
 * What came of listing the user on the roster of a space Home's catalog holds,
 * as {@link joinVisitedSpaceOf} takes that step: `not-social` for a space of a
 * kind the share intake does not admit, or the {@link SpaceRefusal} vetting
 * gave the space as a space of its kind, with nothing read of its roster;
 * `no-profile` where Home lists no profile, so that nothing was listed; and
 * otherwise the {@link ProfileListing}.
 */
export type RosterListing =
  | "not-social"
  | SpaceRefusal
  | "no-profile"
  | ProfileListing;

/**
 * Joins `identity`, whose Home's result is `home`, to `space`, a space of
 * `kind`: one it was admitted to by an invitation, whose preview names the
 * kind, or one it visits, whose declared kind {@link joinVisitedSpaceOf}
 * reads:
 *
 * 1. refuses a kind the share intake does not admit, and vets the space as a
 *    space of that kind for `identity`, as the intake vets an offered one;
 * 2. sends Home's `registerSharedSpace` the space, this runtime's host, the
 *    kind, the space's title, which is a room's own title and a Loom's name,
 *    and the profile joined with, as the intake does for an offer;
 * 3. for a `fabrichat-room` Home holds, newly or already, or registered with
 *    a result not readable here, has Home's chat manager accept the room, as
 *    the intake does for a new one (`acceptRoom()`). Joining by a link or a
 *    visit is the person's own choice to have the room listed, so the acceptance
 *    restores an entry they archived, where the intake's leaves one archived.
 *    A room Home holds already is accepted too, so that a join made again
 *    after one whose acceptance failed accepts it;
 * 4. adds the profile joined with to the space's roster, through the root's
 *    `addParticipant`, unless the participants the root offers list it
 *    already ({@link listProfileIn}).
 *
 * The profile joined with is the root of the space `profile` when given, the
 * profile an invitation addressed to the user names, if that space's root is
 * a document of its own, and otherwise the one Home's `#profile` puts first,
 * if Home lists any. With no profile, nothing is added to the roster.
 *
 * @throws When reading what vetting needs fails other than by a refusal of
 *   access, or when the host cannot tell the space's kind.
 */
export async function joinSocialSpaceOf(
  runtime: Runtime,
  home: Cell<unknown>,
  identity: DID,
  space: DID,
  kind: string,
  profile?: DID,
): Promise<SocialSpaceJoin> {
  if (!ADMITTED_SPACE_KINDS.has(kind)) return { decision: "not-social" };
  const root = await vetSpace(runtime, space, identity, kind);
  if (!isCell(root)) return { decision: root };

  const joinedWith = profile === undefined
    ? (await profilesOf(runtime, home))[0]
    : await rootOf(runtime, profile);
  const title = await titleOf(root, kind);
  const registering = await callVerb(
    runtime,
    home.getAsNormalizedFullLink(),
    "registerSharedSpace",
    {
      space,
      host: normalizeSpaceHost(new URL(runtime.apiUrl).origin).origin,
      kind,
      ...(title === undefined ? {} : { title }),
      ...(joinedWith === undefined ? {} : { profile: joinedWith.space }),
    },
  );
  if (registering.status !== "settled") {
    return { decision: "registration-failed", detail: registering.message };
  }
  const status = registrationStatus(registering);
  let accept: RoomAcceptance | undefined;
  if (
    kind === CHAT_ROOM_SPACE_KIND &&
    (status.decision !== "conflict" || status.registration !== undefined)
  ) {
    accept = acceptRoom(home, root, { keepArchived: false })
      ? "sent"
      : "missing";
  }

  const listed = joinedWith !== undefined &&
    await listProfileIn(runtime, root, joinedWith, [joinedWith]) !== "failed";
  return {
    ...status,
    listed,
    ...(accept === undefined ? {} : { accept }),
  };
}

/**
 * What came of a visit, as {@link joinVisitedSpaceOf} takes its steps:
 * `joined`, what joining the space as a social space came to, for a space
 * Home's catalog holds no entry for; `listed`, what listing the user on the
 * space's roster came to, for a space it holds one for; neither where Home has
 * no `registerSharedSpace`; and `decision`, what came of telling Home's chat
 * manager of the room the space declares, as `joinVisitedRoomOf()` decides.
 */
export interface SocialSpaceVisit {
  /** What joining the space came to, for a space Home's catalog lacks. */
  joined?: SocialSpaceJoin;

  /** What listing the user came to, for a space Home's catalog holds. */
  listed?: RosterListing;

  /** What came of telling the chat manager of the space's room. */
  decision: JoinVisitDecision;
}

/**
 * Joins `identity`, whose Home's result is `home`, to `space`, a space it
 * visits:
 *
 * 1. where Home has a `registerSharedSpace`, once the identity is found to be
 *    able to write to the space, by the kind the space declares, or as a
 *    Loom's where it declares none:
 *    - where Home's shared-space catalog holds no entry for the space, joins
 *      it as {@link joinSocialSpaceOf} does, with the profile Home's
 *      `#profile` puts first;
 *    - where it holds one, archived included, lists the user on the space's
 *      roster: vets the space as joining it does, and adds the profile Home's
 *      `#profile` puts first unless the roster lists one of the profiles Home
 *      lists already ({@link listProfileIn});
 * 2. tells Home's chat manager of the room the space declares, as
 *    `joinVisitedRoomOf()` does, so that the manager brings what it records
 *    of a room it lists up to date, and lists a Loom's declared conversation.
 *
 * A space the catalog holds an entry for is not joined again: of Home's
 * catalog, the visit reads only that entry, which loads no other space it
 * lists. Of the space, it reads what vetting reads and the participants its
 * root offers, as links, which loads none of the profiles they name, and it
 * writes nothing there for a user the roster lists, beyond what the chat
 * manager's handling of step 2 writes, which is nothing for a room the
 * person's chats list. That handling lists again a room the person archived,
 * and lists nothing for a conversation whose container is archived.
 *
 * Resolves once the join's calls have settled and the chat manager's event is
 * sent, which is before the manager has handled it.
 *
 * @throws When reading what vetting needs fails other than by a refusal of
 *   access, or when the host cannot tell the space's kind. A failure of step
 *   1 is thrown once step 2 has been taken.
 */
export async function joinVisitedSpaceOf(
  runtime: Runtime,
  home: Cell<unknown>,
  identity: DID,
  space: DID,
): Promise<SocialSpaceVisit> {
  // The room a space declares is the chat manager's to hear of whatever came
  // of joining the space, so a failure there waits until it has been told.
  let joining: Omit<SocialSpaceVisit, "decision"> = {};
  let failure: { error: unknown } | undefined;
  try {
    joining = await joinOrListOf(runtime, home, identity, space);
  } catch (error) {
    failure = { error };
  }
  const decision = await joinVisitedRoomOf(runtime, home, identity, space);
  if (failure !== undefined) throw failure.error;
  return { ...joining, decision };
}

/**
 * Helper for {@link joinVisitedSpaceOf}, which takes its first step, and
 * returns what came of it, empty where it does nothing.
 */
async function joinOrListOf(
  runtime: Runtime,
  home: Cell<unknown>,
  identity: DID,
  space: DID,
): Promise<Omit<SocialSpaceVisit, "decision">> {
  if (home.key("registerSharedSpace").getRaw() === undefined) return {};
  const entry = home.key("sharedSpaceCatalog").key("entries").key(space);
  const catalogued = await entry.asSchema(ENTRY_SCHEMA).pull() !== undefined;
  // The kind is read only of a space the identity can write to, as vetting
  // reads it.
  const root = await vetWritableSpaceRoot(runtime, space, identity);
  if (!isCell(root)) {
    return catalogued ? { listed: root } : { joined: { decision: root } };
  }
  const kind = await runtime.spaceKind(space) ?? LOOM_SPACE_KIND;
  if (!catalogued) {
    return {
      joined: await joinSocialSpaceOf(runtime, home, identity, space, kind),
    };
  }
  if (!ADMITTED_SPACE_KINDS.has(kind)) return { listed: "not-social" };
  const vetted = await vetSpace(runtime, space, identity, kind);
  if (!isCell(vetted)) return { listed: vetted };
  const profiles = await profilesOf(runtime, home);
  if (profiles.length === 0) return { listed: "no-profile" };
  return {
    listed: await listProfileIn(runtime, vetted, profiles[0], profiles),
  };
}

/** What {@link joinOrListOf} reads of a catalog entry: whether it is. */
const ENTRY_SCHEMA = { type: "object" } as const;

/**
 * Adds `profile` to the roster of `root`, a social space's root, through its
 * `addParticipant`, unless the participants `root` offers list one of `own`
 * already, and returns what came of it. The participants are read as links,
 * each compared with `own` by the profile it names, so the read loads only
 * what the root's space holds, and none of the profiles listed, each in its
 * owner's space. A roster listing one of `own` is sent nothing, so nothing is
 * written in the space.
 */
async function listProfileIn(
  runtime: Runtime,
  root: Cell<unknown>,
  profile: Cell<unknown>,
  own: readonly Cell<unknown>[],
): Promise<ProfileListing> {
  const listed = await root.asSchema(PARTICIPANTS_SCHEMA).key("participants")
    .pull();
  if (
    Array.isArray(listed) &&
    listed.some((entry) => own.some((each) => areLinksSame(entry, each)))
  ) {
    return "found";
  }
  const listing = await callVerb(
    runtime,
    root.getAsNormalizedFullLink(),
    "addParticipant",
    { profile: profile.getAsLink() },
  );
  return listing.status === "settled" ? "added" : "failed";
}

/**
 * What {@link listProfileIn} reads of a root: the participants it offers, each
 * as a link to its profile, which reading does not load.
 */
const PARTICIPANTS_SCHEMA = {
  type: "object",
  properties: {
    participants: {
      type: "array",
      items: { type: "unknown", asCell: ["cell"] },
    },
  },
} as const;

/**
 * Helper for {@link joinSocialSpaceOf}, which returns what `call`, a settled
 * call of Home's `registerSharedSpace`, decided, with, for a `conflict` over
 * the profile, whether Home registered the space newly or found it, or
 * `sent` where the call returned no result that says.
 */
function registrationStatus(call: VerbCallSettled): {
  decision: "registered" | "existing" | "conflict" | "sent";
  registration?: "registered" | "existing";
} {
  const result = call.result;
  if (!isObjectNotArray(result)) return { decision: "sent" };
  const { status, registration } = result;
  if (status === "registered" || status === "existing") {
    return { decision: status };
  }
  if (status === "conflict") {
    return registration === "registered" || registration === "existing"
      ? { decision: "conflict", registration }
      : { decision: "conflict" };
  }
  return { decision: "sent" };
}

/**
 * Helper for {@link joinSocialSpaceOf} and {@link joinOrListOf}, which returns
 * the profiles `home` lists that are the user's own, in the order Home's
 * `#profile` puts them, so that the first is the one it resolves to.
 */
async function profilesOf(
  runtime: Runtime,
  home: Cell<unknown>,
): Promise<Cell<unknown>[]> {
  const { candidates } = await loadProfileCandidates(runtime, home);
  return orderProfileCandidates(runtime, home, home.space, candidates).ordered;
}

/**
 * Helper for {@link joinSocialSpaceOf}, which returns the root of `space`, a
 * profile's space, whose root is the profile, or `undefined` when it has none
 * or links one in another space.
 */
async function rootOf(
  runtime: Runtime,
  space: DID,
): Promise<Cell<unknown> | undefined> {
  const slot = runtime.getSpaceCell(space).key("defaultPattern");
  await slot.sync();
  if (slot.getRaw() === undefined) return undefined;
  const root = (slot.get() as Cell<unknown> | undefined)?.resolveAsCell();
  return root?.space === space ? root : undefined;
}

/**
 * Helper for {@link joinSocialSpaceOf}, which returns the title of `root`, a
 * root of a space of `kind`, or `undefined` where it has none: a room's is the
 * one its `about` record holds, as the chat manager lists a room under, since
 * the name a room shows falls back to one that names no room, as an untitled
 * direct room's "Direct chat" does, which would stand in a direct room's list
 * entry for its counterpart; any other root's is the name it shows.
 */
async function titleOf(
  root: Cell<unknown>,
  kind: string,
): Promise<string | undefined> {
  const titled = root.asSchema(TITLE_SCHEMA);
  await titled.sync();
  const read = titled.get();
  const title = kind === CHAT_ROOM_SPACE_KIND
    ? read?.about?.title
    : read?.$NAME;
  return typeof title === "string" && title !== "" ? title : undefined;
}

/** What {@link titleOf} reads of a root. */
const TITLE_SCHEMA = {
  type: "object",
  properties: {
    $NAME: { type: "string" },
    about: { type: "object", properties: { title: { type: "string" } } },
  },
} as const;
