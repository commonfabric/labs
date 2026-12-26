/// <reference path="../../../runtime/core/compiler/rendered-controls.d.ts" />

/** Follows two members through the composer, reactions, edits and removals. */

import {
  button,
  control,
  controlTest,
  field,
  test,
  wait,
} from "@commonfabric/pattern-language/test";

import { FabriChat } from "./main.tsx";
import { Note } from "./note.tsx";
import { People } from "./people.fixture.tsx";
import { Poll } from "./poll.fixture.tsx";

/** A refusal leaves the text in the composer for another attempt. */
export const composer = controlTest(
  "keeps a refused draft and clears a sent one",
  (t) => {
    const ada = t.owner("Ada");
    const tab = ada.session("Second tab");
    const ben = t.writer("Ben");
    const people = People({});
    const room = FabriChat({ attachments: [], profile: people });
    return [
      ada.sends(people.rename, { displayName: "Ada" }),
      ben.sees(room.profileName, ""),
      ben.fills(field("Message", room), "unavailable"),
      ben.presses(button("Send", room)).refused("evidence"),
      ben.sees(field("Message", room).value, "unavailable"),
      ben.lacks(button("Join participants", room)),
      ada.fills(field("Message", room), "  "),
      ada.presses(button("Send", room)).refused("handler"),
      ada.sees(field("Message", room).value, "  "),
      tab.sees(field("Message", room).value, ""),
      ada.sees(room.messages, []),
      ada.fills(field("Message", room), "Hello"),
      ada.presses(button("Send", room)),
      ada.sees(field("Message", room).value, ""),
      ben.sees(room.messages, [{
        body: { name: "Ada", text: "Hello" },
        status: "live",
        edited: false,
      }]),
      ben.sees(field("Message", room).value, "unavailable"),
      ben.presses(button("Clear", room)),
      ben.sees(field("Message", room).value, ""),
      ben.lacks(button("Edit", room)),
      ben.lacks(button("Delete", room)),
      ada.sees(button("Edit", room).count, 1),
      ada.sees(button("Delete", room).count, 1),
    ];
  },
);

/** A reader without a profile sees the prompt, and a join adds one entry. */
export const roster =
  test("lists each participant once after an explicit join", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const people = People({});
    const room = FabriChat({ attachments: [], profile: people });
    return [
      ada.sends(people.rename, { displayName: "Ada" }),
      ada.sees(room.participants, []),
      ben.sees(
        control("p", "", room).all.textContent,
        [
          "Design studio",
          "Set a display name in your home profile to send messages.",
          "In Home, open Profile to create or select your profile.",
          "Post in Design studio",
        ],
      ),
      ada.presses(button("Join participants", room)),
      ada.lacks(button("Join participants", room)),
      ben.sees(room.participants, [{ name: "Ada" }]),
      ben.sends(people.rename, { displayName: "Bea" }),
      ben.sees(room.profileName, "Bea"),
      ben.sees(room.participants, [{ name: "Ada" }]),
      ben.presses(button("Join participants", room)),
      ada.sees(room.participants, [{ name: "Ada" }, { name: "Bea" }]),
      ben.lacks(button("Join participants", room)),
      // Only the group's owner sees the controls for access and moderation.
      ada.sees(field("Rename group", room).count, 1),
      ada.sees(
        control("p", "", room).all.textContent,
        (texts) => texts.some((text) => text === "Manage access in Members."),
      ),
      ben.lacks(field("Rename group", room)),
    ];
  });

/** The check mark marks the viewer's own reaction. */
export const reactions = controlTest(
  "counts both members' reactions and marks each viewer's own",
  (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const people = People({});
    const room = FabriChat({ attachments: [], profile: people });
    return [
      ada.sends(people.rename, { displayName: "Ada" }),
      ada.fills(field("Message", room), "Hello"),
      ada.presses(button("Send", room)),
      ben.presses(button("👍 0", room)).refused("evidence"),
      ben.sends(people.rename, { displayName: "Bea" }),
      ada.presses(button("👍 0", room)),
      ada.sees(button("👍 1 ✓", room).count, 1),
      ben.sees(button("👍 1", room).count, 1),
      ada.presses(button("👍 1 ✓", room)),
      ada.sees(button("👍 0", room).count, 1),
      ben.sees(button("👍 0", room).count, 1),
      ada.presses(button("👍 0", room)),
      ben.presses(button("👍 1", room)),
      ben.presses(button("❤️ 0", room)),
      ada.sees(button("👍 2 ✓", room).count, 1),
      ben.sees(button("👍 2 ✓", room).count, 1),
      ada.sees(button("❤️ 1", room).count, 1),
      ben.sees(button("❤️ 1 ✓", room).count, 1),
      ben.presses(button("👍 2 ✓", room)),
      ada.sees(button("👍 1 ✓", room).count, 1),
      ben.sees(button("👍 1", room).count, 1),
      ben.sees(button("❤️ 1 ✓", room).count, 1),
      ada.sees(room.reactions, 2),
    ];
  },
);

/** The editor belongs to one session and replaces its composer. */
export const editor = controlTest(
  "edits a message in place and refuses an empty replacement",
  (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const people = People({});
    const room = FabriChat({ attachments: [], profile: people });
    return [
      ada.sends(people.rename, { displayName: "Ada" }),
      ada.fills(field("Message", room), "Hello"),
      ada.presses(button("Send", room)),
      ada.presses(button("Edit", room)),
      ada.sees(button("Cancel edit", room).count, 1),
      ada.sees(
        control("div", "", room).all.textContent,
        (texts) => texts.some((text) => text === "Cancel editEditing “Hello”"),
      ),
      ada.lacks(button("Send", room)),
      ben.lacks(button("Cancel edit", room)),
      ben.sees(button("Send", room).count, 1),
      ada.fills(field("Message", room), " "),
      ada.presses(button("Save", room)).refused("handler"),
      ada.sees(field("Message", room).value, " "),
      ada.sees(button("Save", room).count, 1),
      ben.sees(room.messages, [{ body: { text: "Hello" }, edited: false }]),
      ada.fills(field("Message", room), "Updated"),
      ada.presses(button("Save", room)),
      ada.lacks(button("Cancel edit", room)),
      ada.sees(field("Message", room).value, ""),
      ben.sees(room.messages, [{
        body: { name: "Ada", text: "Updated" },
        edited: true,
      }]),
      ada.presses(button("Edit", room)),
      ada.fills(field("Message", room), "Discarded"),
      ada.presses(button("Cancel edit", room)),
      ada.lacks(button("Save", room)),
      ben.sees(room.messages, [{ body: { text: "Updated" } }]),
    ];
  },
);

/** An edit starts from the message and leaves the unsent text alone. */
export const drafted = controlTest(
  "edits the message's own text and keeps the unsent draft",
  (t) => {
    const ada = t.owner("Ada");
    const people = People({});
    const room = FabriChat({ attachments: [], profile: people });
    return [
      ada.sends(people.rename, { displayName: "Ada" }),
      ada.fills(field("Message", room), "Hello"),
      ada.presses(button("Send", room)),
      ada.fills(field("Message", room), "Not sent yet"),
      ada.presses(button("Edit", room)),
      ada.sees(field("Message", room).value, "Hello"),
      ada.presses(button("Save", room)),
      ada.sees(room.messages, [{ body: { text: "Hello" } }]),
      ada.sees(field("Message", room).value, "Not sent yet"),
      ada.presses(button("Edit", room)),
      ada.fills(field("Message", room), "Hello, all"),
      // The message keeps its Edit button while its editor is open.
      ada.presses(button("Edit", room)),
      ada.sees(field("Message", room).value, "Hello, all"),
      ada.presses(button("Save", room)),
      ada.sees(room.messages, [{ body: { text: "Hello, all" } }]),
      ada.sees(field("Message", room).value, "Not sent yet"),
      ada.presses(button("Edit", room)),
      ada.fills(field("Message", room), "Discarded"),
      ada.presses(button("Cancel edit", room)),
      ada.sees(field("Message", room).value, "Not sent yet"),
      ada.presses(button("Edit", room)),
      ada.sees(field("Message", room).value, "Hello, all"),
    ];
  },
);

/** The test clock starts at 2023-11-14 22:13:20 UTC. */
export const times = test("shows when each message was sent", (t) => {
  const ada = t.owner("Ada");
  const people = People({});
  const room = FabriChat({
    attachments: [],
    profile: people,
    messages: [{
      room: "studio",
      stamp: "Just now",
      status: "live",
      edited: false,
      sent: 1690000000,
      replies: 0,
    }],
  });
  return [
    ada.sends(people.rename, { displayName: "Ada" }),
    wait({ minutes: 5 }),
    ada.fills(field("Message", room), "Hello"),
    ada.presses(button("Send", room)),
    wait({ hours: 1 }),
    ada.sees(
      control("small", "", room).all.textContent,
      (texts) =>
        texts.some((text) => text === "2023-07-22 04:26 UTC") &&
        texts.some((text) => text === "2023-11-14 22:18 UTC") &&
        texts.every((text) => text !== "Just now"),
    ),
  ];
});

/** The save applies to the message chosen last. */
export const switched = controlTest(
  "moves the one open editor to another message",
  (t) => {
    const ada = t.owner("Ada");
    const people = People({});
    const room = FabriChat({ attachments: [], profile: people });
    return [
      ada.sends(people.rename, { displayName: "Ada" }),
      ada.fills(field("Message", room), "Root"),
      ada.presses(button("Send", room)),
      ada.presses(button("0 replies", room)),
      ada.fills(field("Thread reply", room), "Reply"),
      ada.presses(button("Reply in thread", room)),
      ada.presses(button("Edit", room)),
      ada.presses(button("Edit reply", room)),
      ada.sees(button("Cancel edit", room).count, 1),
      ada.fills(field("Message", room), "Changed"),
      ada.presses(button("Save", room)),
      ada.sees(room.messages, [
        { body: { text: "Root" }, edited: false },
        { body: { text: "Changed" }, edited: true },
      ]),
    ];
  },
);

/** The author keeps the byline, and only the owner can remove it. */
export const removal = controlTest(
  "keeps the author's name on a deleted message until it is obliterated",
  (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const people = People({});
    const room = FabriChat({ attachments: [], profile: people });
    return [
      ada.sends(people.rename, { displayName: "Ada" }),
      ben.sends(people.rename, { displayName: "Bea" }),
      ben.fills(field("Message", room), "Second author"),
      ben.presses(button("Send", room)),
      ada.lacks(button("Edit", room)),
      ada.lacks(button("Delete", room)),
      ben.lacks(button("Obliterate", room)),
      ada.presses(button("❤️ 0", room)),
      ben.presses(button("Delete", room)),
      ada.lacks(button("Delete message and keep author name", room)),
      ben.presses(button("Keep message", room)),
      ada.sees(room.messages, [{ status: "live" }]),
      ben.presses(button("Delete", room)),
      ben.presses(button("Delete message and keep author name", room)),
      ada.sees(room.messages, [{
        body: { name: "Bea", text: "" },
        status: "deleted",
      }]),
      ada.sees(room.reactions, 0),
      ben.lacks(button("Edit", room)),
      ben.lacks(button("Quote", room)),
      ada.presses(button("Obliterate", room)),
      ben.lacks(button("Remove message and author details", room)),
      ada.presses(button("Keep message", room)),
      ada.sees(room.messages, [{ body: { name: "Bea" }, status: "deleted" }]),
      ada.presses(button("Obliterate", room)),
      ada.presses(button("Remove message and author details", room)),
      ben.sees(room.messages, [{ body: undefined, status: "obliterated" }]),
      ada.lacks(button("Obliterate", room)),
    ];
  },
);

/** A quote belongs to the person who chose it until they post it. */
export const quotes = controlTest(
  "posts a quote with the answer of the person who chose it",
  (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const people = People({});
    const room = FabriChat({ attachments: [], profile: people });
    return [
      ada.sends(people.rename, { displayName: "Ada" }),
      ben.sends(people.rename, { displayName: "Bea" }),
      ben.fills(field("Message", room), "Question"),
      ben.presses(button("Send", room)),
      ada.presses(button("Quote", room)),
      ada.sees(button("Cancel quote", room).count, 1),
      ada.sees(
        control("div", "", room).all.textContent,
        (texts) =>
          texts.some((text) => text === "Replying to Question Cancel quote"),
      ),
      ben.lacks(button("Cancel quote", room)),
      ada.fills(field("Message", room), "Answer"),
      ada.presses(button("Send", room)),
      ada.lacks(button("Cancel quote", room)),
      ben.sees(room.messages, [
        { body: { text: "Question" }, quote: undefined },
        { body: { text: "Answer" }, quote: { body: { text: "Question" } } },
      ]),
    ];
  },
);

/** The draft survives the refusal, and dropping the quote lets it post. */
export const staleQuote = controlTest(
  "keeps the draft when the quoted message was deleted",
  (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const people = People({});
    const room = FabriChat({ attachments: [], profile: people });
    return [
      ada.sends(people.rename, { displayName: "Ada" }),
      ben.sends(people.rename, { displayName: "Bea" }),
      ben.fills(field("Message", room), "Question"),
      ben.presses(button("Send", room)),
      ada.presses(button("Quote", room)),
      ben.presses(button("Delete", room)),
      ben.presses(button("Delete message and keep author name", room)),
      ada.fills(field("Message", room), "Preserved"),
      ada.presses(button("Send", room)).refused("handler"),
      ada.sees(field("Message", room).value, "Preserved"),
      ada.sees(button("Cancel quote", room).count, 1),
      ada.sees(room.messages, [{ status: "deleted" }]),
      ada.presses(button("Cancel quote", room)),
      // The tombstone still accepts a reply.
      ada.presses(button("0 replies", room)),
      ada.fills(field("Thread reply", room), "After deletion"),
      ada.presses(button("Reply in thread", room)),
      ben.sees(button("1 reply", room).count, 1),
      ada.presses(button("Send", room)),
      ben.sees(room.messages, [
        { status: "deleted", replies: 1 },
        { body: { text: "After deletion" } },
        { body: { text: "Preserved" }, quote: undefined, root: undefined },
      ]),
    ];
  },
);

/** Each person opens their own thread and keeps a separate reply draft. */
export const threads = controlTest(
  "keeps replies, drafts and counts with their thread",
  (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const people = People({});
    const room = FabriChat({ attachments: [], profile: people });
    return [
      ada.sends(people.rename, { displayName: "Ada" }),
      ben.sends(people.rename, { displayName: "Bea" }),
      ada.fills(field("Message", room), "Root"),
      ada.presses(button("Send", room)),
      ben.fills(field("Message", room), "main draft"),
      ben.presses(button("0 replies", room)),
      ben.sees(button("Close thread", room).count, 1),
      ada.lacks(button("Close thread", room)),
      ben.fills(field("Thread reply", room), "  "),
      ben.presses(button("Reply in thread", room)).refused("handler"),
      ben.sees(field("Thread reply", room).value, "  "),
      ben.fills(field("Thread reply", room), "From Bea"),
      ben.presses(button("Reply in thread", room)),
      ben.sees(field("Thread reply", room).value, ""),
      ben.sees(field("Message", room).value, "main draft"),
      ada.sees(button("1 reply", room).count, 1),
      // The main view lists the root alone.
      ada.sees(button("Quote", room).count, 1),
      ada.sees(room.messages, [
        { body: { text: "Root" }, root: undefined, replies: 1 },
        { body: { text: "From Bea" }, root: { body: { text: "Root" } } },
      ]),
      ada.presses(button("1 reply", room)),
      ada.lacks(button("Edit reply", room)),
      ada.lacks(button("Delete reply", room)),
      ada.sees(button("Obliterate reply", room).count, 1),
      ben.lacks(button("Obliterate reply", room)),
      ben.presses(button("Edit reply", room)),
      ben.fills(field("Message", room), "Revised"),
      ben.presses(button("Save", room)),
      ada.sees(room.messages, [
        { edited: false },
        { body: { text: "Revised" }, edited: true },
      ]),
      ben.presses(button("Delete reply", room)),
      ben.presses(button("Delete message and keep author name", room)),
      ben.lacks(button("Delete reply", room)),
      // A deleted reply still counts.
      ada.sees(button("1 reply", room).count, 1),
      ada.sees(room.messages, [
        { status: "live" },
        { status: "deleted", body: { name: "Bea" } },
      ]),
      // A quote chosen for the main view stays out of the reply.
      ada.presses(button("Quote", room)),
      ada.fills(field("Thread reply", room), "In thread"),
      ada.presses(button("Reply in thread", room)),
      ada.sees(button("Cancel quote", room).count, 1),
      ada.sees(button("2 replies", room).count, 1),
      ben.sees(room.messages, [
        { status: "live" },
        { status: "deleted" },
        { body: { text: "In thread" }, quote: undefined },
      ]),
    ];
  },
);

/** The window belongs to a session, so a new session starts at the end. */
export const pages = controlTest(
  "shows the last thirty messages until a session asks for more",
  (t) => {
    const ada = t.owner("Ada");
    const tab = ada.session("Second tab");
    const ben = t.writer("Ben");
    const people = People({});
    const room = FabriChat({
      attachments: [],
      profile: people,
      messages: [
        {
          room: "studio",
          stamp: "Earlier",
          sent: 0,
          replies: 1,
          edited: false,
          status: "live",
        },
        {
          room: "studio",
          stamp: "Earlier",
          sent: 1,
          replies: 0,
          edited: false,
          status: "live",
        },
        {
          room: "studio",
          stamp: "Earlier",
          sent: 2,
          replies: 0,
          edited: false,
          status: "live",
        },
        {
          room: "studio",
          stamp: "Earlier",
          sent: 3,
          replies: 0,
          edited: false,
          status: "live",
        },
        {
          room: "studio",
          stamp: "Earlier",
          sent: 4,
          replies: 0,
          edited: false,
          status: "live",
        },
        {
          room: "studio",
          stamp: "Earlier",
          sent: 5,
          replies: 0,
          edited: false,
          status: "live",
        },
        {
          room: "studio",
          stamp: "Earlier",
          sent: 6,
          replies: 0,
          edited: false,
          status: "live",
        },
        {
          room: "studio",
          stamp: "Earlier",
          sent: 7,
          replies: 0,
          edited: false,
          status: "live",
        },
        {
          room: "studio",
          stamp: "Earlier",
          sent: 8,
          replies: 0,
          edited: false,
          status: "live",
        },
        {
          room: "studio",
          stamp: "Earlier",
          sent: 9,
          replies: 0,
          edited: false,
          status: "live",
        },
        {
          room: "studio",
          stamp: "Earlier",
          sent: 10,
          replies: 0,
          edited: false,
          status: "live",
        },
        {
          room: "studio",
          stamp: "Earlier",
          sent: 11,
          replies: 0,
          edited: false,
          status: "live",
        },
        {
          room: "studio",
          stamp: "Earlier",
          sent: 12,
          replies: 0,
          edited: false,
          status: "live",
        },
        {
          room: "studio",
          stamp: "Earlier",
          sent: 13,
          replies: 0,
          edited: false,
          status: "live",
        },
        {
          room: "studio",
          stamp: "Earlier",
          sent: 14,
          replies: 0,
          edited: false,
          status: "live",
        },
        {
          room: "studio",
          stamp: "Earlier",
          sent: 15,
          replies: 0,
          edited: false,
          status: "live",
        },
        {
          room: "studio",
          stamp: "Earlier",
          sent: 16,
          replies: 0,
          edited: false,
          status: "live",
        },
        {
          room: "studio",
          stamp: "Earlier",
          sent: 17,
          replies: 0,
          edited: false,
          status: "live",
        },
        {
          room: "studio",
          stamp: "Earlier",
          sent: 18,
          replies: 0,
          edited: false,
          status: "live",
        },
        {
          room: "studio",
          stamp: "Earlier",
          sent: 19,
          replies: 0,
          edited: false,
          status: "live",
        },
        {
          room: "studio",
          stamp: "Earlier",
          sent: 20,
          replies: 0,
          edited: false,
          status: "live",
        },
        {
          room: "studio",
          stamp: "Earlier",
          sent: 21,
          replies: 0,
          edited: false,
          status: "live",
        },
        {
          room: "studio",
          stamp: "Earlier",
          sent: 22,
          replies: 0,
          edited: false,
          status: "live",
        },
        {
          room: "studio",
          stamp: "Earlier",
          sent: 23,
          replies: 0,
          edited: false,
          status: "live",
        },
        {
          room: "studio",
          stamp: "Earlier",
          sent: 24,
          replies: 0,
          edited: false,
          status: "live",
        },
        {
          room: "studio",
          stamp: "Earlier",
          sent: 25,
          replies: 0,
          edited: false,
          status: "live",
        },
        {
          room: "studio",
          stamp: "Earlier",
          sent: 26,
          replies: 0,
          edited: false,
          status: "live",
        },
        {
          room: "studio",
          stamp: "Earlier",
          sent: 27,
          replies: 0,
          edited: false,
          status: "live",
        },
        {
          room: "studio",
          stamp: "Earlier",
          sent: 28,
          replies: 0,
          edited: false,
          status: "live",
        },
        {
          room: "studio",
          stamp: "Earlier",
          sent: 29,
          replies: 0,
          edited: false,
          status: "live",
        },
      ],
    });
    return [
      ada.sends(people.rename, { displayName: "Ada" }),
      ada.sees(button("Quote", room).count, 30),
      ada.sees(button("0 replies", room).count, 29),
      ada.lacks(button("Show earlier messages", room)),
      ada.fills(field("Message", room), "Newest"),
      ada.presses(button("Send", room)),
      // The first message alone has a reply, so its label marks its place.
      ada.sees(button("Quote", room).count, 30),
      ada.lacks(button("1 reply", room)),
      ada.presses(button("Show earlier messages", room)),
      ada.sees(button("Quote", room).count, 31),
      ada.sees(button("1 reply", room).count, 1),
      ada.lacks(button("Show earlier messages", room)),
      tab.sees(button("Quote", room).count, 30),
      tab.lacks(button("1 reply", room)),
      ben.sees(button("Quote", room).count, 30),
      ben.sees(button("Show earlier messages", room).count, 1),
    ];
  },
);

/** A room starts empty. Members share a live piece, post it and withdraw it. */
export const attachments = controlTest(
  "shares a poll with another member who can pin it",
  (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const people = People({});
    const reader = t.reader("Reader");
    const poll = Poll({});
    const room = FabriChat({ attachments: [], profile: people });
    return [
      ada.sends(people.rename, { displayName: "Ada" }),
      ada.sees(room.cards, []),
      reader.sends(room.share, { item: poll }).refused("role"),
      ada.sends(room.share, { item: poll }),
      ben.sees(room.cards, [{ title: "Shared piece" }]),
      reader.sends(room.unshare, ({ read }) => ({ card: read(room.cards)[0] }))
        .refused("role"),
      ada.sends(room.share, { item: poll }).refused("handler"),
      ada.presses(button("Best day?", room)),
      ada.sees(button("Best day? ×", room).count, 1),
      ben.sees(button("Best day? ×", room).count, 0),
      ada.presses(button("Best day? ×", room)),
      ada.lacks(button("Best day? ×", room)),
      ada.presses(button("Send", room)).refused("handler"),
      ada.presses(button("Best day?", room)),
      ada.presses(button("Send", room)),
      ada.lacks(button("Best day? ×", room)),
      ben.sees(room.messages, [{
        body: { text: "" },
        card: { title: "Shared piece" },
      }]),
      ben.sees(button("Toggle pin · Best day?", room).count, 1),
      ben.presses(button("Best day?", room)),
      ben.sends(poll.toggle, undefined),
      ada.sees(poll.pinned, true),
      ada.presses(button("Remove · Poll · Pinned", room)),
      ben.sees(room.cards, []),
      ben.lacks(button("Poll · Pinned", room)),
      ben.lacks(button("Poll · Pinned ×", room)),
      ben.lacks(button("Toggle pin · Poll · Pinned", room)),
    ];
  },
);

/** The room counts pins and unpins on the card that members share. */
export const notePins = controlTest(
  "keeps the room card in step with its note across members and sessions",
  (t) => {
    const ada = t.owner("Ada");
    const reopened = ada.session("Reopened");
    const ben = t.writer("Ben");
    const people = People({});
    const note = Note({ title: "Garden notes" });
    const room = FabriChat({
      attachments: [],
      profile: people,
      cards: [{
        note,
        room: "studio",
        title: "Garden notes",
        kind: "piece",
        value: "",
        pinChanges: 0,
      }],
    });
    return [
      ada.sends(people.rename, { displayName: "Ada" }),
      ada.presses(button("Garden notes", room)),
      ada.presses(button("Send", room)),
      ben.sees(button("Toggle pin · Garden notes", room).count, 1),
      ben.sees(room.cards, [{ pinChanges: 0 }]),
      ben.sends(note.toggle, undefined),
      // The pattern runner sends the room's follow-up separately.
      ada.sends(room.recordPins, ({ read }) => ({ card: read(room.cards)[0] })),
      ada.sends(room.recordPins, ({ read }) => ({ card: read(room.cards)[0] })),
      reopened.sees(room.cards, [{ pinChanges: 1 }]),
      reopened.sees(note.pinChanges, 1),
      ada.sends(note.toggle, undefined),
      ada.sends(room.recordPins, ({ read }) => ({ card: read(room.cards)[0] })),
      ben.sees(room.cards, [{ pinChanges: 2 }]),
      ben.sees(note.pinChanges, 2),
    ];
  },
);

/** A direct room has no group controls, and each person removes their own. */
export const direct = controlTest(
  "limits a direct room to its two authors' own messages",
  (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const people = People({});
    const room = FabriChat({
      attachments: [],
      direct: "direct",
      profile: people,
    });
    return [
      ada.sends(people.rename, { displayName: "Ada" }),
      ada.presses(button("Join participants", room)),
      ben.sees(room.participants, [{ name: "Ada" }]),
      ada.lacks(field("Rename group", room)),
      ada.fills(field("Message", room), "Personal"),
      ada.presses(button("Send", room)),
      ada.sees(button("Edit", room).count, 1),
      ada.sees(button("Delete", room).count, 1),
      ada.sees(button("Obliterate", room).count, 1),
      ben.lacks(button("Edit", room)),
      ben.lacks(button("Delete", room)),
      ben.lacks(button("Obliterate", room)),
      ben.sends(people.rename, { displayName: "Bea" }),
      ben.sees(button("Join participants", room).count, 1),
      ben.presses(button("Join participants", room)),
      ben.lacks(button("Join participants", room)),
      ada.sees(room.participants, [{ name: "Ada" }, { name: "Bea" }]),
      ben.fills(field("Message", room), "Private reply"),
      ben.presses(button("Send", room)),
      ada.sees(room.messages, [
        { body: { name: "Ada", text: "Personal" } },
        { body: { name: "Bea", text: "Private reply" } },
      ]),
      ben.sees(room.messages, [
        { body: { name: "Ada", text: "Personal" } },
        { body: { name: "Bea", text: "Private reply" } },
      ]),
      ada.sees(button("Obliterate", room).count, 1),
      ben.lacks(button("Obliterate", room)),
      ben.sees(button("Edit", room).count, 1),
    ];
  },
);
