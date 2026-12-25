/** Drives one durable membership intent across two independent spaces. */

import { deriveProtocolEventId } from "@commonfabric/pattern-language/home-steps";
import {
  type Bytes,
  type EventOutcome,
  invitationKey,
  spaceArguments,
  spaceVerbs,
} from "@commonfabric/client/protocol";

import type { PersonalDirectory } from "./directory.ts";

/** Entry read from the target space, independent of the directory row ID. */
export interface Membership {
  /** The principal's own 16-byte member entry, in hex. */
  membershipId: string;

  /** Effective role, including a possible grant to everyone. */
  role: string;
}

/** Operations on the target's reserved instance under the same principal. */
export interface MembershipTarget {
  /** Principal from the authenticated welcome. */
  principal: string;

  /** Space DID. */
  did: string;

  /** Reserved instance ID. */
  instance: string;

  /** Returns no entry only for confirmed absence. */
  me(): Promise<Membership | undefined>;

  /** Sends directly, keeping secret-bearing arguments out of replay storage. */
  send(handler: number, args: Bytes, eventId: string): Promise<EventOutcome>;
}

/** Home operations used to start a join and finish a pending membership change. */
type MembershipDirectory = Pick<
  PersonalDirectory,
  "principal" | "pending" | "spaces" | "join" | "record" | "remove"
>;

/** Returns the event ID of a run's step, which every client derives alike. */
const stepId = (run: { id: string }, step: string) =>
  deriveProtocolEventId(Uint8Array.fromHex(run.id), step).toHex();

/** Resumes from fresh reads even when neither server retains any receipts. */
export function resumeRun(
  directory: MembershipDirectory,
  target: MembershipTarget,
  runId: string,
  secret?: Bytes,
) {
  return driveRun(directory, target, runId, false, secret);
}

/** The gesture must redeem even when the principal already has a role. */
async function driveRun(
  directory: MembershipDirectory,
  target: MembershipTarget,
  runId: string,
  fresh: boolean,
  secret?: Bytes,
) {
  checkTarget(directory, target);
  const run = (await directory.pending()).find((row) => row.id === runId);
  if (!run) return "complete";
  if (target.did !== run.did || target.instance !== run.instance) {
    throw new Error("Target instance unconfirmed");
  }
  const step = (name: string) => stepId(run, name);
  let entry = fresh && run.invitationId ? undefined : await target.me();
  if (run.kind === "leave") {
    if (entry?.membershipId === run.membershipId) {
      const receipt = await target.send(
        spaceVerbs.leave,
        spaceArguments(new Map()),
        step("leave"),
      );
      entry = await target.me();
      if (entry?.membershipId === run.membershipId) {
        throw new Error("Leave unconfirmed (" + receipt.kind + ")");
      }
    }
    await directory.remove(run, step("removeMembership"));
  } else {
    // Only an entry acquired during this run demonstrates a lost redemption.
    // An existing member may be redeeming a promotion to a higher role.
    if (
      run.invitationId && (!entry || entry.membershipId === run.membershipId)
    ) {
      if (!secret && run.needsSecret) return "needs-secret";
      const receipt = await target.send(
        spaceVerbs.redeem,
        invitationKey(Uint8Array.fromHex(run.invitationId), secret),
        step("redeem"),
      );
      if (receipt.kind !== "committed") throw new Error("Redemption refused");
      entry = await target.me();
    }
    if (!entry) throw new Error("Membership unconfirmed");
    await directory.record(run, entry, step("recordSpace"));
  }
  const saved = (await directory.spaces()).find((s) => s.did === run.did);
  if (
    (run.kind === "leave"
      ? saved?.membershipId === run.membershipId
      : saved?.membershipId !== entry?.membershipId) ||
    (await directory.pending()).some((row) => row.id === runId)
  ) {
    throw new Error("Directory change unconfirmed");
  }
  return "complete";
}

/** Rejects a mixed-principal session before recording any intent. */
function checkTarget(directory: MembershipDirectory, target: MembershipTarget) {
  if (
    !target.principal || directory.principal !== target.principal ||
    target.did === directory.principal
  ) {
    throw new Error("Expected two spaces for the same principal");
  }
}

/** Begins a new leave for the exact entry visible in the directory. */
export async function leaveRowSpace(
  target: MembershipTarget,
  directory: PersonalDirectory,
  eventId?: string,
) {
  checkTarget(directory, target);
  const saved = (await directory.spaces()).find((s) => s.did === target.did);
  if (!saved) {
    if (await target.me()) throw new Error("Target absence unconfirmed");
    return;
  }
  const id = await directory.leave(
    target.did,
    target.instance,
    saved.membershipId,
    eventId,
  );
  return resumeRun(directory, target, id);
}

/** Removes a membership from Home after the person has left the space. */
export async function forgetMembership(
  directory: PersonalDirectory,
  { did, instance, membershipId }: {
    did: string;
    instance: string;
    membershipId: string;
  },
) {
  let run = (await directory.pending()).find((r) =>
    r.kind === "leave" && r.did === did && r.membershipId === membershipId
  );
  if (
    !run &&
    (await directory.spaces()).some((s) =>
      s.did === did && s.membershipId === membershipId
    )
  ) {
    const id = await directory.leave(did, instance, membershipId);
    run = (await directory.pending()).find((r) => r.id === id);
  }
  if (run) await directory.remove(run, stepId(run, "removeMembership"));
}

/**
 * Ends a leave that has not reached its space. Home has no step that ends the
 * run alone, so this takes the space off the list and puts it back as it was.
 * The run that puts it back begins first, so that the next page finishes it if
 * this one stops in between.
 */
export async function dismissLeave(
  directory: PersonalDirectory,
  run: Awaited<ReturnType<PersonalDirectory["pending"]>>[number],
) {
  const saved = (await directory.spaces()).find((s) =>
    s.did === run.did && s.membershipId === run.membershipId
  );
  const id = saved && await directory.join(run.did, run.instance, "", false);
  const listing = (await directory.pending()).find((r) => r.id === id);
  await directory.remove(run, stepId(run, "removeMembership"));
  if (!saved || !listing) return;
  await directory.record(listing, saved, stepId(listing, "recordSpace"));
  if (saved.name) await directory.rename(saved.did, saved.name);
}

/** A link can omit the instance, which a pending Home run already names. */
interface InvitationTarget {
  /** Space DID from the link. */
  did: string;

  /** Instance supplied by the link or a successful preview. */
  instance?: string;

  /** Previews the invitation only when neither the link nor Home has a route. */
  open(instance?: string): Promise<MembershipTarget>;
}

/** Starts redemption, or records a membership already granted by creation. */
export async function joinRowSpace(
  destination: MembershipTarget | InvitationTarget,
  directory: MembershipDirectory,
  invitationId = "",
  secret?: Bytes,
  eventId?: string,
) {
  const { did, instance } = destination;
  const pending = invitationId || eventId
    ? (await directory.pending()).find((run) =>
      run.kind === "join" && run.did === did &&
      (instance === undefined || run.instance === instance) &&
      run.invitationId === invitationId && run.needsSecret === !!secret
    )
    : undefined;
  const target = "open" in destination
    ? await destination.open(instance ?? pending?.instance)
    : destination;
  checkTarget(directory, target);
  if (pending) return resumeRun(directory, target, pending.id, secret);
  const id = await directory.join(
    target.did,
    target.instance,
    invitationId,
    !!secret,
    eventId,
  );
  return driveRun(directory, target, id, true, secret);
}

/** The acceptance gesture itself writes the join run in the personal space. */
export async function acceptRowOffer(
  target: MembershipTarget,
  directory: PersonalDirectory,
  delivery: string,
) {
  checkTarget(directory, target);
  const id = await directory.accept(delivery);
  return driveRun(directory, target, id, true);
}
