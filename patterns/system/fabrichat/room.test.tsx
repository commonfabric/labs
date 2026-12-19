/** Checks the reader's main timeline without performing a write. */

import { test } from "@commonfabric/pattern-language/test";

import { Room } from "./room.tsx";

/** The list preserves whitespace, repeated bodies and arrival order. */
export const repeated = test("keeps both occurrences of the same text", (t) => {
  const alice = t.owner("Alice");
  const room = Room({
    messages: [
      { key: "first", body: "  Hello, team  ", sentAt: 1 },
      { key: "second", body: "Hi, Alice", sentAt: 2 },
      { key: "third", body: "Hi, Alice", sentAt: 2 },
    ],
  });
  return [
    alice.sees(room.latest, [{ key: "first", body: "  Hello, team  " }, {
      key: "second",
      body: "Hi, Alice",
    }, { key: "third", body: "Hi, Alice" }]),
    alice.sees(room.count, 3),
    alice.sees(room.hasOlder, false),
  ];
});

/** A thread-only reply contributes to the total but occupies no main slot. */
export const timeline =
  test("keeps both kinds of tombstone and replies visible in the main view", (t) => {
    const alice = t.owner("Alice");
    const room = Room({
      messages: [
        { key: "first", body: "  Hello, everyone  ", sentAt: 1 },
        { key: "second", body: "", sentAt: 2, tombstone: { removed: false } },
        { key: "third", body: "", sentAt: 3, tombstone: { removed: true } },
        {
          key: "fourth",
          body: "In thread",
          sentAt: 4,
          replyTo: { thread: "first", shownIn: "thread" },
        },
        {
          key: "fifth",
          body: "In both",
          sentAt: 5,
          replyTo: { thread: "first", shownIn: "both" },
        },
        {
          key: "sixth",
          body: "Quoting you",
          sentAt: 6,
          replyTo: { quotes: "first", shownIn: "main" },
        },
      ],
    });
    return [
      alice.sees(room.latest, [
        { body: "  Hello, everyone  " },
        { body: "This message was deleted." },
        { body: "This message was removed." },
        { body: "In both" },
        { body: "Quoting you" },
      ]),
      alice.sees(room.count, 6),
      alice.sees(room.threads, [{ title: "Hello, everyone", replyCount: 2 }]),
    ];
  });
