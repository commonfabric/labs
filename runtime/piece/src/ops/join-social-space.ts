/**
 * Joining a social space the user was let into by an invitation: the host
 * has Home register the space under its kind, has Home's chat manager accept
 * a room it newly registers, and adds the profile the user joins with to the
 * space's roster, as the share intake (`share-intake.ts`) does for a space
 * offered to the user and its sender does when offering it. An invitation has
 * no sender to write the roster, so the join writes it.
 * `docs/features/private-inbox.md` describes the whole arrangement.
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
import { acceptRoom, ADMITTED_SPACE_KINDS } from "./share-intake.ts";
import {
  CHAT_ROOM_SPACE_KIND,
  type SpaceRefusal,
  vetSpace,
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
 * Joins `identity`, whose Home's result is `home`, to `space`, a space it was
 * admitted to by an invitation naming `kind`, the space's kind as the
 * invitation's preview says it:
 *
 * 1. refuses a kind the share intake does not admit, and vets the space as a
 *    space of that kind for `identity`, as the intake vets an offered one;
 * 2. sends Home's `registerSharedSpace` the space, this runtime's host, the
 *    kind, the title the space's root shows, and the profile joined with, as
 *    the intake does for an offer;
 * 3. for a `fabrichat-room` Home holds, newly or already, or registered with
 *    a result not readable here, has Home's chat manager accept the room, as
 *    the intake does for a new one (`acceptRoom()`). Joining by a link is
 *    the person's own choice to have the room listed, so the acceptance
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
  const title = await titleOf(root);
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
 * Helper for {@link joinSocialSpaceOf}, which returns the title `root` shows,
 * or `undefined` where it shows none.
 */
async function titleOf(root: Cell<unknown>): Promise<string | undefined> {
  const named = root.asSchema(TITLE_SCHEMA);
  await named.sync();
  const name = named.get()?.$NAME;
  return typeof name === "string" && name !== "" ? name : undefined;
}

/** What {@link titleOf} reads of a root. */
const TITLE_SCHEMA = {
  type: "object",
  properties: { $NAME: { type: "string" } },
} as const;
