/** Text and thread titles in the reader's message list. */

import { pattern, type PatternState } from "@commonfabric/pattern-language";

import { threadExcerpt } from "./logic.ts";

/** Uses the removal marker when a tombstone has no byline. */
export function bodyText(
  body: string,
  tombstone: { removed: boolean } | undefined,
): string {
  if (tombstone === undefined) return body;
  return tombstone.removed
    ? "This message was removed."
    : "This message was deleted.";
}

/** An explicit title takes precedence over the root's current text. */
export function threadTitleOf(
  title: string | undefined,
  body: string,
  tombstone: { removed: boolean } | undefined,
): string {
  const text = bodyText(body, tombstone);
  return title ?? (text.trim() === "" ? "Attachments" : threadExcerpt(text));
}

/** Reactions on one message grouped by the profile that made them. */
interface ReactingProfile {
  reactions: { emoji: string; sentAt: number }[];
}

/** Counts each profile once per emoji, in order of first use. */
export const ReactionView = pattern(
  (s: PatternState<{ profiles: ReactingProfile[] }>) => {
    const ordered = s.profiles.flatMap((profile) => profile.reactions).toSorted(
      (a, b) => a.sentAt - b.sentAt,
    );
    const first = ordered.filter((r, i) =>
      ordered.findIndex((other) => other.emoji === r.emoji) === i
    );
    return {
      tallies: first.map((item) => ({
        emoji: item.emoji,
        count:
          s.profiles.filter((profile) =>
            profile.reactions.some((r) => r.emoji === item.emoji)
          ).length,
      })),
    };
  },
);
