/**
 * Joining a social space the user was let into by an invitation, or visits
 * with Home not listing it: the host has Home register the space under its
 * kind, has Home's chat manager accept a room it newly registers, and adds
 * the profile the user joins with to the space's roster, as the share intake
 * (`share-intake.ts`) does for a space offered to the user and its sender
 * does when offering it. An invitation, like a visit, has no sender to write
 * the roster, so the join writes it. `docs/features/private-inbox.md`
 * describes the whole arrangement.
 */

import type { DID } from "@commonfabric/identity";
import {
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
 * and, beside a registration, whether the profile joined with was added to
 * the space's roster, which is `false` with no profile to add, and, for a
 * room the join has Home's chat manager accept, what came of that.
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
 *    `addParticipant`.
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
    ? await firstProfileOf(runtime, home)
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

  let listed = false;
  if (joinedWith !== undefined) {
    const listing = await callVerb(
      runtime,
      root.getAsNormalizedFullLink(),
      "addParticipant",
      { profile: joinedWith.getAsLink() },
    );
    listed = listing.status === "settled";
  }
  return {
    ...status,
    listed,
    ...(accept === undefined ? {} : { accept }),
  };
}

/**
 * What came of a visit, as {@link joinVisitedSpaceOf} takes its steps:
 * `joined`, what joining the space as a social space came to, absent where
 * Home's catalog holds an entry for the space already or Home has no
 * `registerSharedSpace`; and `decision`, what came of telling Home's chat
 * manager of the room the space declares, as `joinVisitedRoomOf()` decides.
 */
export interface SocialSpaceVisit {
  /** What joining the space came to, for a space Home's catalog lacks. */
  joined?: SocialSpaceJoin;

  /** What came of telling the chat manager of the space's room. */
  decision: JoinVisitDecision;
}

/**
 * Joins `identity`, whose Home's result is `home`, to `space`, a space it
 * visits:
 *
 * 1. where Home's shared-space catalog holds no entry for the space, and Home
 *    has a `registerSharedSpace`, joins it as {@link joinSocialSpaceOf} does,
 *    by the kind the space declares, or as a Loom's where it declares none,
 *    once the identity is found to be able to write to it, with the profile
 *    Home's `#profile` puts first;
 * 2. tells Home's chat manager of the room the space declares, as
 *    `joinVisitedRoomOf()` does, so that the manager brings what it records
 *    of a room it lists up to date, and lists a Loom's declared conversation.
 *
 * A space the catalog holds an entry for, archived included, is not joined
 * again: of Home's catalog, the visit reads only that entry, which loads no
 * other space, and it writes nothing in the space beyond what the chat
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
  let joined: SocialSpaceJoin | undefined;
  let failure: { error: unknown } | undefined;
  try {
    joined = await joinUnlistedSpaceOf(runtime, home, identity, space);
  } catch (error) {
    failure = { error };
  }
  const decision = await joinVisitedRoomOf(runtime, home, identity, space);
  if (failure !== undefined) throw failure.error;
  return joined === undefined ? { decision } : { joined, decision };
}

/**
 * Helper for {@link joinVisitedSpaceOf}, which takes its first step, and
 * returns what came of it, or `undefined` where it joins nothing.
 */
async function joinUnlistedSpaceOf(
  runtime: Runtime,
  home: Cell<unknown>,
  identity: DID,
  space: DID,
): Promise<SocialSpaceJoin | undefined> {
  if (home.key("registerSharedSpace").getRaw() === undefined) return undefined;
  const entry = home.key("sharedSpaceCatalog").key("entries").key(space);
  if (await entry.asSchema(ENTRY_SCHEMA).pull() !== undefined) {
    return undefined;
  }
  // The kind is read only of a space the identity can write to, as vetting
  // reads it.
  const root = await vetWritableSpaceRoot(runtime, space, identity);
  if (!isCell(root)) return { decision: root };
  const kind = await runtime.spaceKind(space) ?? LOOM_SPACE_KIND;
  return await joinSocialSpaceOf(runtime, home, identity, space, kind);
}

/** What {@link joinUnlistedSpaceOf} reads of a catalog entry: whether it is. */
const ENTRY_SCHEMA = { type: "object" } as const;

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
 * Helper for {@link joinSocialSpaceOf}, which returns the profile Home's
 * `#profile` puts first among those `home` lists, or `undefined` when it
 * lists none.
 */
async function firstProfileOf(
  runtime: Runtime,
  home: Cell<unknown>,
): Promise<Cell<unknown> | undefined> {
  const { candidates } = await loadProfileCandidates(runtime, home);
  return orderProfileCandidates(runtime, home, home.space, candidates)
    .ordered[0];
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
