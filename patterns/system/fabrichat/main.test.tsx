/** Drives the navigation and draft handlers shared with the FabriChat UI. */

import { button, field, test } from "@commonfabric/pattern-language/test";

import { RoomEditor } from "./editor.tsx";

/** Clearing a draft leaves a reply intact. */
export const drafts = test("keeps the two editors independent", (t) => {
  const alice = t.owner("Alice");
  const chat = RoomEditor({});
  return [
    alice.sees(chat.draft, ""),
    alice.sends(chat.input, { detail: { value: " Hello " } }),
    alice.sends(chat.keepReply, { detail: { value: "Reply" } }),
    alice.sees(chat.draft, " Hello "),
    alice.sees(chat.replyDraft, "Reply"),
    alice.sends(chat.clear, undefined),
    alice.sees(chat.draft, ""),
    alice.sees(chat.replyDraft, "Reply"),
  ];
});

/** Changes to either draft stay in the writing session, even for the same actor. */
export const sessions =
  test("isolates drafts across sessions and writers", (t) => {
    const alice = t.owner("Alice");
    const other = alice.session("Laptop");
    const bob = t.writer("Bob");
    const chat = RoomEditor({});
    return [
      alice.fills(field("Message", chat), "Hello"),
      alice.fills(field("Thread reply", chat), "Reply"),
      other.sees(chat.draft, ""),
      other.sees(chat.replyDraft, ""),
      bob.sees(chat.draft, ""),
      bob.sees(chat.replyDraft, ""),
      other.fills(field("Message", chat), "Other"),
      bob.fills(field("Thread reply", chat), "Bob"),
      alice.sees(chat.draft, "Hello"),
      alice.sees(chat.replyDraft, "Reply"),
      alice.presses(button("Clear", chat)),
      alice.sees(chat.draft, ""),
      alice.sees(chat.replyDraft, "Reply"),
      other.sees(chat.draft, "Other"),
      bob.sees(chat.replyDraft, "Bob"),
    ];
  });

/** Expansion stops at the last page and leaves the other session at thirty. */
export const timeline =
  test("expands the visible window in one session", (t) => {
    const alice = t.owner("Alice");
    const other = alice.session("Laptop");
    const chat = RoomEditor({});
    return [
      alice.sees(chat.count, 30),
      alice.presses(button("Show earlier messages", chat)),
      alice.sees(chat.count, 60),
      alice.presses(button("Show earlier messages", chat)),
      alice.sees(chat.count, 90),
      alice.presses(button("Show earlier messages", chat)),
      alice.sees(chat.count, 100),
      alice.lacks(button("Show earlier messages", chat)),
      other.sees(chat.count, 30),
      other.sends(chat.earlier, { count: 30 }),
      other.sees(chat.count, 60),
      alice.sees(chat.count, 100),
    ];
  });

/** A choice is personal and stays inside the current room. */
export const attachments =
  test("selects only current room cards and clears the choice", (t) => {
    const alice = t.owner("Alice");
    const tab = alice.session("Second tab");
    const bob = t.writer("Bob");
    const chat = RoomEditor({
      cards: [{
        room: "studio",
        title: "Studio",
        kind: "note",
        value: "Notes",
        pinChanges: 0,
      }, {
        room: "second",
        title: "Second",
        kind: "note",
        value: "Notes",
        pinChanges: 0,
      }],
    });
    return [
      alice.sees(chat.picked, undefined),
      alice.sends(chat.choose, ({ read }) => ({ card: read(chat.cards)[0] })),
      alice.sees(chat.picked, "Studio"),
      alice.sends(chat.choose, ({ read }) => ({ card: read(chat.cards)[1] }))
        .refused("handler"),
      tab.sees(chat.picked, "Studio"),
      bob.sees(chat.picked, undefined),
      tab.sends(chat.detach, undefined),
      alice.sees(chat.picked, undefined),
      alice.lacks(button("Second", chat)),
      alice.presses(button("Studio", chat)),
      tab.sees(chat.picked, "Studio"),
      alice.presses(button("Studio ×", chat)),
      tab.sees(chat.picked, undefined),
    ];
  });
