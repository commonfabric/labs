import { handler, type Stream } from "commonfabric";
import type { ParticipantProfile } from "../loom/participants.tsx";

/**
 * Lists the viewer in a social space: bound to the space's root's
 * `addParticipant` and the viewer's `#profile`, it adds the viewer's own
 * profile to the root's roster. The event carries no profile: the one it lists
 * is always the sender's own. A host that admits its user to the space sends
 * it, on joining and on each open; the roster adds a profile once, so a repeat
 * changes nothing. A send that arrives before the viewer's profile resolves
 * lists nothing, and the next send lists them.
 *
 * The write is `addParticipant`'s, so it lands only where the sender may write
 * the space, and lists a profile, not a member: the space's access list alone
 * says who is a member, and with what level (`memberSet()`).
 *
 * `void`, not an empty object: a host's send and a rendered click arrive with
 * fields a closed empty object would refuse.
 */
export const joinAsViewer = handler<
  void,
  {
    join: Stream<{ profile: ParticipantProfile }>;
    profile: ParticipantProfile | undefined;
  }
>((_, { join, profile }) => {
  // An unresolved profile arrives as an empty cell, and linking it would
  // record no profile at all.
  const target = profile?.resolveAsCell();
  if (target === undefined || target.get() === undefined) return;
  join.send({ profile: target });
});
