/** Membership changes for a FabriChat room. */

import type { PatternState, Principal } from "@commonfabric/pattern-language";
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
