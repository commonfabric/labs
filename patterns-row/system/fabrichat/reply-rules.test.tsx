/** Checks the titles and flat membership of the room's thread summaries. */

import { test } from "@commonfabric/pattern-language/test";

import { Room } from "./room.tsx";

/** A title applies to the thread and a main quote starts no new one. */
export const titles =
  test("uses a saved title before falling back to a root excerpt", (t) => {
    const alice = t.owner("Alice");
    const room = Room({
      messages: [
        { key: "root", body: "Root", sentAt: 1, threadTitle: "Planning" },
        {
          key: "other",
          body:
            "Where should we go for the team lunch on Friday afternoon, and who books?",
          sentAt: 2,
        },
        {
          key: "post",
          body: "Plain post",
          sentAt: 3,
          replyTo: { thread: "root", shownIn: "thread" },
        },
        {
          key: "both",
          body: "Quoting the post",
          sentAt: 4,
          replyTo: { thread: "root", quotes: "post", shownIn: "both" },
        },
        {
          key: "quote",
          body: "Quoting the long one",
          sentAt: 5,
          replyTo: { quotes: "other", shownIn: "main" },
        },
        {
          key: "answer",
          body: "Another post",
          sentAt: 6,
          replyTo: { thread: "other", shownIn: "thread" },
        },
      ],
    });
    return [
      alice.sees(room.threads, [{
        key: "root",
        title: "Planning",
        replyCount: 2,
        latestReplyAt: 4,
      }, {
        key: "other",
        title: "Where should we go for the team lunch on Friday…",
        replyCount: 1,
        latestReplyAt: 6,
      }]),
      alice.sends(
        room.openThread,
        ({ read }) => ({ root: read(room.messages)[0] }),
      ),
      alice.sees(room.thread, [{ key: "root" }, { key: "post" }, {
        key: "both",
      }]),
      alice.sends(
        room.openThread,
        ({ read }) => ({ root: read(room.messages)[2] }),
      ).refused("handler"),
      alice.sees(room.count, 6),
      alice.sees(room.thread, [{ key: "root" }, { key: "post" }, {
        key: "both",
      }]),
    ];
  });
