/**
 * A social space's participants as its root offers them: the list its roster
 * stores, offered as a link to that list rather than as a copy of it.
 */

import type { Cell } from "commonfabric";
import type {
  ParticipantProfile,
  ParticipantRosterCell,
} from "../loom/participants.tsx";

/**
 * Returns a link to the profiles `roster` stores, for a social space's root to
 * offer as its `participants`. What a root stores for it is that link, which
 * stays the same however the list changes, so a reader of the participants
 * reads the list as stored, whether or not any runtime has derived anything of
 * the root since the list last changed: a handler reading the participants of
 * many spaces reads each space's list without deriving its root. The list is
 * absent until the first `addParticipant`, so the output that offers it is
 * optional.
 */
export const participantsLink = (
  roster: ParticipantRosterCell,
): Cell<ParticipantProfile[] | undefined> => roster.key("items");
