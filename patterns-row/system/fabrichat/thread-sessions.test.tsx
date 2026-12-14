/** A reader's open thread follows that reader across sessions. */

import { button, test } from "@commonfabric/pattern-language/test";

import { Room } from "./room.tsx";

/** Opening another root never changes another person's thread. */
export const independent =
  test("keeps each reader on their chosen thread", (t) => {
    const alice = t.owner("Alice");
    const tab = alice.session("Second tab");
    const bob = t.writer("Bob");
    const room = Room({
      messages: [{ key: "a", body: "Hello", sentAt: 1 }, {
        key: "b",
        body: "Other",
        sentAt: 2,
      }],
    });
    return [
      alice.sees(room.latest, [{ body: "Hello" }, { body: "Other" }]),
      alice.presses(button("Thread · Hello", room)),
      alice.sees(room.thread, [{ body: "Hello" }]),
      tab.sees(room.thread, [{ body: "Hello" }]),
      bob.sees(room.latest, [{ body: "Hello" }, { body: "Other" }]),
      bob.sees(room.thread, []),
      bob.lacks(button("Close thread", room)),
      bob.presses(button("Thread · Other", room)),
      bob.sees(room.thread, [{ body: "Other" }]),
      alice.sees(room.thread, [{ body: "Hello" }]),
      tab.presses(button("Close thread", room)),
      alice.sees(room.thread, []),
      bob.sees(room.thread, [{ body: "Other" }]),
    ];
  });
