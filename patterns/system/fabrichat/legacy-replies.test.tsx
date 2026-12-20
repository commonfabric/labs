/** Checks how replies without a thread or quote appear in a conversation. */

import { test } from "@commonfabric/pattern-language/test";

import { Room } from "./room.tsx";

/** A reply without a destination contributes to the warning, never a thread. */
export const legacy =
  test("shows only legacy replies addressed to the main view", (t) => {
    const reader = t.owner("Alice");
    const room = Room({
      messages: [
        { key: "root", body: "Root", sentAt: 1 },
        {
          key: "old",
          body: "Old quote",
          sentAt: 2,
          replyTo: { shownIn: "main" },
        },
        {
          key: "both",
          body: "Old both",
          sentAt: 3,
          replyTo: { shownIn: "both" },
        },
        {
          key: "thread",
          body: "Old thread-only",
          sentAt: 4,
          replyTo: { shownIn: "thread" },
        },
      ],
    });
    const fresh = Room({});
    return [
      reader.sees(room.legacyReplies, 3),
      reader.sees(room.threads, []),
      reader.sees(room.latest, [{ body: "Root" }, { body: "Old quote" }, {
        body: "Old both",
      }]),
      reader.sees(room.display, "block"),
      reader.sees(
        room.warning,
        "3 messages here were sent with an earlier FabriChat. Each is shown without what it replied to, and one sent only to a thread isn't shown.",
      ),
      reader.sees(fresh.legacyReplies, 0),
      reader.sees(fresh.display, "none"),
    ];
  });
