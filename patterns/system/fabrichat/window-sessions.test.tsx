/** Checks the session that owns each window in a shared conversation. */

import { test } from "@commonfabric/pattern-language/test";

import { Room } from "./room.tsx";

/** Reusing a window name in a second session leaves the first selection intact. */
export const independent =
  test("keeps named windows local to each reader", (t) => {
    const alice = t.owner("Alice");
    const tab = alice.session("Second tab");
    const bob = t.writer("Bob");
    const room = Room({
      messages: [{ key: "a", body: "A", sentAt: 1 }, {
        key: "b",
        body: "B",
        sentAt: 2,
      }],
    });
    return [
      alice.sends(room.window, {
        op: "open",
        requestId: "alice",
        windowId: "main",
        from: { before: "end" },
        count: 2,
      }),
      alice.sees(room.windows, [{
        windowId: "main",
        requestId: "alice",
        messages: [{ body: "A" }, { body: "B" }],
      }]),
      tab.sees(room.windows, []),
      tab.sends(room.window, {
        op: "open",
        requestId: "tab",
        windowId: "main",
        from: { before: "end" },
        count: 1,
      }),
      bob.sees(room.windows, []),
      bob.sends(room.window, {
        op: "open",
        requestId: "bob",
        windowId: "main",
        from: { after: "start" },
        count: 1,
      }),
      tab.sees(room.windows, [{
        windowId: "main",
        requestId: "tab",
        messages: [{ body: "B" }],
      }]),
      bob.sees(room.windows, [{
        windowId: "main",
        requestId: "bob",
        messages: [{ body: "A" }],
      }]),
      alice.sees(room.windows, [{
        windowId: "main",
        requestId: "alice",
        messages: [{ body: "A" }, { body: "B" }],
      }]),
    ];
  });
