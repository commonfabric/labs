/** Tests the ends, replacement and capacity of a reader's windows. */

import { test } from "@commonfabric/pattern-language/test";

import { Room } from "./room.tsx";

/** The main window excludes a thread-only reply and a thread includes its root. */
export const ends =
  test("opens the main view and the thread independently", (t) => {
    const alice = t.owner("Alice");
    const bob = t.writer("Bob");
    const room = Room({
      messages: [
        { key: "a", body: "A", sentAt: 1 },
        {
          key: "reply",
          body: "In A",
          sentAt: 2,
          replyTo: { thread: "a", shownIn: "thread" },
        },
        { key: "b", body: "B", sentAt: 3 },
        { key: "c", body: "C", sentAt: 4 },
      ],
    });
    return [
      alice.sends(room.window, {
        op: "open",
        requestId: "r1",
        windowId: "newest",
        from: { before: "end" },
        count: 2,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "r2",
        windowId: "oldest",
        from: { after: "start" },
        count: 2,
      }),
      alice.sends(
        room.window,
        ({ read }) => ({
          op: "open",
          requestId: "r3",
          windowId: "thread",
          root: read(room.messages)[0],
          from: { before: "end" },
          count: 10,
        }),
      ),
      alice.sees(room.windows, [
        {
          windowId: "newest",
          requestId: "r1",
          messages: [{ body: "B" }, { body: "C" }],
          hasOlder: true,
          hasNewer: false,
        },
        {
          windowId: "oldest",
          requestId: "r2",
          messages: [{ body: "A" }, { body: "B" }],
          hasOlder: false,
          hasNewer: true,
        },
        {
          windowId: "thread",
          requestId: "r3",
          root: "a",
          messages: [{ body: "A" }, { body: "In A" }],
          hasOlder: false,
          hasNewer: false,
        },
      ]),
      alice.sends(room.window, {
        op: "open",
        requestId: "r4",
        windowId: "newest",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(
        room.window,
        ({ read }) => ({
          op: "open",
          requestId: "r5",
          windowId: "reply",
          root: read(room.messages)[1],
          from: { before: "end" },
          count: 2,
        }),
      ),
      alice.sends(room.window, {
        op: "open",
        requestId: "r6",
        windowId: "nowhere",
        count: 2,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "r11",
        windowId: "elsewhere",
        from: { before: "start", after: "end" },
        count: 2,
      }),
      alice.sees(room.windows, [
        { windowId: "oldest" },
        { windowId: "thread" },
        {
          windowId: "newest",
          requestId: "r4",
          messages: [{ body: "C" }],
          hasOlder: true,
          hasNewer: false,
        },
      ]),
      alice.sends(room.window, {
        op: "close",
        requestId: "r7",
        windowId: "oldest",
      }),
      alice.sees(room.windows, [{ windowId: "thread" }, {
        windowId: "newest",
        requestId: "r4",
        messages: [{ body: "C" }],
        hasOlder: true,
        hasNewer: false,
      }]),
      bob.sees(room.windows, []),
      // Each step crosses the actual event boundary, including the last free slot.
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-0",
        windowId: "fill-0",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-1",
        windowId: "fill-1",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-2",
        windowId: "fill-2",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-3",
        windowId: "fill-3",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-4",
        windowId: "fill-4",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-5",
        windowId: "fill-5",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-6",
        windowId: "fill-6",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-7",
        windowId: "fill-7",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-8",
        windowId: "fill-8",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-9",
        windowId: "fill-9",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-10",
        windowId: "fill-10",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-11",
        windowId: "fill-11",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-12",
        windowId: "fill-12",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-13",
        windowId: "fill-13",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-14",
        windowId: "fill-14",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-15",
        windowId: "fill-15",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-16",
        windowId: "fill-16",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-17",
        windowId: "fill-17",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-18",
        windowId: "fill-18",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-19",
        windowId: "fill-19",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-20",
        windowId: "fill-20",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-21",
        windowId: "fill-21",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-22",
        windowId: "fill-22",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-23",
        windowId: "fill-23",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-24",
        windowId: "fill-24",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-25",
        windowId: "fill-25",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-26",
        windowId: "fill-26",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-27",
        windowId: "fill-27",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-28",
        windowId: "fill-28",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-29",
        windowId: "fill-29",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-30",
        windowId: "fill-30",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-31",
        windowId: "fill-31",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-32",
        windowId: "fill-32",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-33",
        windowId: "fill-33",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-34",
        windowId: "fill-34",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-35",
        windowId: "fill-35",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-36",
        windowId: "fill-36",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-37",
        windowId: "fill-37",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-38",
        windowId: "fill-38",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-39",
        windowId: "fill-39",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-40",
        windowId: "fill-40",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-41",
        windowId: "fill-41",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-42",
        windowId: "fill-42",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-43",
        windowId: "fill-43",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-44",
        windowId: "fill-44",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-45",
        windowId: "fill-45",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-46",
        windowId: "fill-46",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "fill-47",
        windowId: "fill-47",
        from: { before: "end" },
        count: 1,
      }),

      alice.sees(room.windows, (windows) => windows.length === 50),
      alice.sends(room.window, {
        op: "open",
        requestId: "r8",
        windowId: "one-too-many",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "r10",
        windowId: "toString",
        from: { before: "end" },
        count: 1,
      }),
      alice.sends(room.window, {
        op: "open",
        requestId: "r9",
        windowId: "newest",
        from: { after: "start" },
        count: 1,
      }),
      alice.sees(
        room.windows,
        (windows) =>
          windows.length === 50 && windows.every((w) =>
            w.windowId !== "one-too-many" && w.windowId !== "toString"
          ) && windows[49].windowId === "newest" &&
          windows[49].messages.length === 1 &&
          windows[49].messages[0].body === "A" && !windows[49].hasOlder &&
          windows[49].hasNewer,
      ),
    ];
  });

/** A window always starts at its root, even when the first reply arrived first. */
export const rootFirst = test("orders a thread window from its root", (t) => {
  const alice = t.owner("Alice");
  const room = Room({
    messages: [
      {
        key: "b",
        body: "Reply",
        sentAt: 2,
        replyTo: { thread: "a", shownIn: "both" },
      },
      { key: "a", body: "Root", sentAt: 1 },
    ],
  });
  return [
    alice.sends(room.window, ({ read }) => ({
      op: "open",
      requestId: "first",
      windowId: "thread",
      root: read(room.messages)[1],
      from: { after: "start" },
      count: 2,
    })),
    alice.sees(room.windows, [{
      root: "a",
      messages: [{ body: "Root" }, { body: "Reply" }],
    }]),
  ];
});
