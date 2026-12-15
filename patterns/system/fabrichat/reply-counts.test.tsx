/** Checks thread counts, titles and times on readable message records. */

import { test } from "@commonfabric/pattern-language/test";

import { Room } from "./room.tsx";

/** A quote alone never forms a thread and a reply to a reply stays flat. */
export const summaries =
  test("includes deleted replies and excludes main-only quotes", (t) => {
    const alice = t.owner("Alice");
    const bob = t.writer("Bob");
    const room = Room({
      messages: [
        { key: "a", body: "Root", sentAt: 1 },
        { key: "b", body: "Other", sentAt: 2 },
        {
          key: "c",
          body: "",
          sentAt: 3,
          tombstone: { removed: false },
          replyTo: { thread: "a", shownIn: "thread" },
        },
        {
          key: "d",
          body: "Second reply",
          sentAt: 4,
          replyTo: { thread: "a", shownIn: "both" },
        },
        {
          key: "e",
          body: "Quoting the root",
          sentAt: 5,
          replyTo: { quotes: "a", shownIn: "main" },
        },
        {
          key: "f",
          body: "",
          sentAt: 6,
          tombstone: { removed: true },
          replyTo: { quotes: "c", thread: "a", shownIn: "thread" },
        },
        {
          key: "g",
          body: "Reply to other",
          sentAt: 7,
          replyTo: { thread: "b", shownIn: "thread" },
        },
      ],
    });
    return [
      alice.sees(room.count, 7),
      alice.sees(room.oldestAt, 1),
      alice.sees(room.newestAt, 7),
      alice.sees(room.threads, [{
        key: "a",
        title: "Root",
        replyCount: 3,
        latestReplyAt: 6,
      }, { key: "b", title: "Other", replyCount: 1, latestReplyAt: 7 }]),
      bob.sees(room.threads, [{
        key: "a",
        title: "Root",
        replyCount: 3,
        latestReplyAt: 6,
      }, { key: "b", title: "Other", replyCount: 1, latestReplyAt: 7 }]),
      alice.sees(room.latest, [{ body: "Root" }, { body: "Other" }, {
        body: "Second reply",
      }, { body: "Quoting the root" }]),
      alice.sends(
        room.openThread,
        ({ read }) => ({ root: read(room.messages)[0] }),
      ),
      alice.sees(room.thread, [
        { body: "Root" },
        { body: "This message was deleted." },
        { body: "Second reply" },
        { body: "This message was removed." },
      ]),
      alice.sends(
        room.openThread,
        ({ read }) => ({ root: read(room.messages)[3] }),
      ).refused("handler"),
      alice.sees(room.thread, [{ key: "a" }, { key: "c" }, { key: "d" }, {
        key: "f",
      }]),
    ];
  });
