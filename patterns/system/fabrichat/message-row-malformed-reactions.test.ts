/** Checks tallies for reactions admitted by the schema. */

import { test } from "@commonfabric/pattern-language/test";

import { ReactionView } from "./message-row.tsx";

/** The three valid reactions in the original row appear in time order. */
export const counts = test("counts each well-formed reaction", (t) => {
  const alice = t.owner("Alice");
  const row = ReactionView({
    profiles: [{ reactions: [{ emoji: "👍", sentAt: 10 }] }, {
      reactions: [{ emoji: "😀", sentAt: 11 }, { emoji: "🎉", sentAt: 12 }],
    }],
  });
  return [
    alice.sees(row.tallies, [{ emoji: "👍", count: 1 }, {
      emoji: "😀",
      count: 1,
    }, { emoji: "🎉", count: 1 }]),
  ];
});

/** Repeating one profile's reaction counts once, even across another profile. */
export const distinct =
  test("orders emoji by first use and counts distinct profiles", (t) => {
    const reader = t.owner("Reader");
    const row = ReactionView({
      profiles: [
        {
          reactions: [
            { emoji: "🎉", sentAt: 12 },
            { emoji: "👍", sentAt: 11 },
            { emoji: "👍", sentAt: 15 },
          ],
        },
        {
          reactions: [{ emoji: "😀", sentAt: 10 }, { emoji: "👍", sentAt: 14 }],
        },
      ],
    });
    return [
      reader.sees(row.tallies, [{ emoji: "😀", count: 1 }, {
        emoji: "👍",
        count: 2,
      }, { emoji: "🎉", count: 1 }]),
    ];
  });
