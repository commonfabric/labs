/** Membership changes for a FabriChat room. */

import {
  type AdmitsSender,
  handler,
  type PatternState,
  type Principal,
  type RequiresOwner,
  space,
} from "@commonfabric/pattern-language";
import type { Conversation } from "./rows.tsx";

/** Removes the invitation along with the participant in the current room. */
export function revokeAccess(
  s: PatternState<Pick<Conversation, "invitations" | "members" | "current">>,
  subject: Principal,
) {
  const old = s.invitations.find((r) => r.subject === subject);
  if (old !== undefined) s.invitations.remove(old);
  removeMember(s, subject);
}

/** Removes the participant only from the selected room. */
export function removeMember(
  s: PatternState<Pick<Conversation, "members" | "current">>,
  subject: Principal,
) {
  const participant = s.members.find((p) =>
    p.room === s.current && p.actor === subject
  );
  if (participant !== undefined) s.members.remove(participant);
}

/** Finds a prior invitation before granting access to a group. */
export function groupInvitation(
  s: PatternState<Pick<Conversation, "invitations" | "direct">>,
  subject: Principal,
) {
  if (s.direct === "direct") {
    throw new Error("Direct chats have two participants.");
  }
  return s.invitations.find((r) => r.subject === subject);
}

export const pickInvitee = handler<
  { value: Principal },
  Pick<Conversation, "invitee">
>(({ value }, s) => {
  s.invitee = value;
});

export const inviteMember = handler<
  RequiresOwner<void>,
  Pick<Conversation, "invitations" | "direct" | "invitee">
>((_, s) => {
  const subject = s.invitee;
  if (subject === undefined) throw new Error("Pick a person first.");
  const old = groupInvitation(s, subject);
  space().give(subject, "writer");
  if (old !== undefined) old.role = "writer";
  else s.invitations.push({ role: "writer", subject });
  s.invitee = undefined;
});

export const removeAccess = handler<
  RequiresOwner<{ subject: Principal }>,
  Pick<Conversation, "invitations" | "members" | "current">
>((event, s) => {
  space().take(event.subject);
  revokeAccess(s, event.subject);
});

/** The caller can remove their own roster row even after losing write access. */
export const leaveRoom = handler<
  AdmitsSender<void>,
  Pick<Conversation, "departed" | "members" | "current">
>((_, s, { issuer }) => {
  removeMember(s, issuer);
  space().leave();
  s.departed = true;
});
export const deleteRoom = handler<
  RequiresOwner<void>,
  Pick<Conversation, "deleted">
>(
  (_, s) => {
    space().delete();
    s.deleted = true;
  },
);
