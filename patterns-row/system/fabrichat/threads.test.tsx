/** Checks entry to a thread through its root and through a shared reply. */

import { button, test } from "@commonfabric/pattern-language/test";

import { Room } from "./room.tsx";

/** A shared reply opens its existing thread and cannot start another. */
export const both =
  test("opens the original thread from a reply shown in both places", (t) => {
    const alice = t.owner("Alice");
    const bob = t.writer("Bob");
    const room = Room({
      messages: [
        { key: "a", body: "Root", sentAt: 1 },
        { key: "b", body: "Other", sentAt: 2 },
        {
          key: "c",
          body: "First reply",
          sentAt: 3,
          replyTo: { thread: "a", shownIn: "thread" },
        },
        {
          key: "d",
          body: "Second reply",
          sentAt: 4,
          replyTo: { thread: "a", shownIn: "thread" },
        },
        {
          key: "e",
          body: "Both ways",
          sentAt: 5,
          replyTo: { thread: "a", shownIn: "both" },
        },
      ],
    });
    return [
      alice.sees(room.latest, [{ body: "Root" }, { body: "Other" }, {
        body: "Both ways",
      }]),
      alice.lacks(button("Thread · Both ways", room)),
      alice.presses(button("Thread · Other", room)),
      alice.sees(room.thread, [{ body: "Other" }]),
      alice.presses(button("Close thread", room)),
      alice.sees(room.thread, []),
      alice.presses(button("In a thread", room)),
      alice.sees(room.thread, [{ body: "Root" }, { body: "First reply" }, {
        body: "Second reply",
      }, { body: "Both ways" }]),
      bob.sees(room.thread, []),
      bob.sees(room.threads, [{ title: "Root", replyCount: 3 }]),
      bob.sends(
        room.followThread,
        ({ read }) => ({ reply: read(room.messages)[2] }),
      ).refused("handler"),
      bob.sees(room.thread, []),
    ];
  });
