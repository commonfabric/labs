/** Checks the projections used to read a conversation. */

import { test } from "@commonfabric/pattern-language/test";

import { ConversationView } from "./logic.ts";
import { Room } from "./room.tsx";

/** A quoted reply can also appear in the main view. */
export const places =
  test("tracks reply counts and newest times independently of order", (t) => {
    const a = t.owner("Alice");
    const view = Room({
      messages: [
        {
          key: "c",
          body: "c",
          sentAt: 30,
          replyTo: { thread: "a", shownIn: "both" },
        },
        { key: "a", body: "a", sentAt: 10 },
        {
          key: "b",
          body: "b",
          sentAt: 20,
          replyTo: { thread: "a", shownIn: "thread" },
        },
        {
          key: "d",
          body: "d",
          sentAt: 40,
          replyTo: { quotes: "a", shownIn: "main" },
        },
        {
          key: "e",
          body: "e",
          sentAt: 50,
          replyTo: { thread: "a", quotes: "b", shownIn: "thread" },
        },
      ],
    });
    return [a.sees(view.places, [
      {
        key: "c",
        inMain: true,
        replies: 0,
        thread: "a",
        latestReplyAt: undefined,
      },
      {
        key: "a",
        inMain: true,
        replies: 3,
        thread: undefined,
        latestReplyAt: 50,
      },
      {
        key: "b",
        inMain: false,
        replies: 0,
        thread: "a",
        latestReplyAt: undefined,
      },
      {
        key: "d",
        inMain: true,
        replies: 0,
        thread: undefined,
        latestReplyAt: undefined,
      },
      {
        key: "e",
        inMain: false,
        replies: 0,
        thread: "a",
        latestReplyAt: undefined,
      },
    ])];
  });

/** Rounds down before capping a window. */
export const counts = test("rounds down before capping a window", (t) => {
  const reader = t.owner("Ada");
  const exact = ConversationView({ count: 3, length: 10 });
  const fraction = ConversationView({ count: 3.7, length: 10 });
  const over = ConversationView({ count: 30, length: 10 });
  return [
    reader.sees(exact.size, 3),
    reader.sees(fraction.size, 3),
    reader.sees(over.size, 10),
  ];
});

/** Returns the newest two messages. */
export const newest = test("returns the newest two messages", (t) => {
  const reader = t.owner("Ada");
  const view = ConversationView({ length: 5, newest: true, count: 2 });
  return [
    reader.sees(view.window, {
      start: 3,
      end: 5,
      hasOlder: true,
      hasNewer: false,
    }),
  ];
});

/** Returns the oldest two messages. */
export const oldest = test("returns the oldest two messages", (t) => {
  const reader = t.owner("Ada");
  const view = ConversationView({ length: 5, newest: false, count: 2 });
  return [
    reader.sees(view.window, {
      start: 0,
      end: 2,
      hasOlder: false,
      hasNewer: true,
    }),
  ];
});

/** Shows the whole view from either end. */
export const bothEnds = test("shows the whole view from either end", (t) => {
  const reader = t.owner("Ada");
  const view = ConversationView({ length: 3, newest: true, count: 7 });
  const other = ConversationView({ length: 3, newest: false, count: 7 });
  return [
    reader.sees(view.window, {
      start: 0,
      end: 3,
      hasOlder: false,
      hasNewer: false,
    }),
    reader.sees(other.window, {
      start: 0,
      end: 3,
      hasOlder: false,
      hasNewer: false,
    }),
  ];
});

/** Keeps an empty view empty. */
export const empty = test("keeps an empty view empty", (t) => {
  const reader = t.owner("Ada");
  const view = ConversationView({ length: 0, newest: true, count: 4 });
  return [
    reader.sees(view.window, {
      start: 0,
      end: 0,
      hasOlder: false,
      hasNewer: false,
    }),
  ];
});

/** Preserves exactly fifty characters. */
export const boundary = test("preserves exactly fifty characters", (t) => {
  const reader = t.owner("Ada");
  const view = ConversationView({
    text: "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx",
  });
  return [
    reader.sees(
      view.excerpt,
      "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx",
    ),
  ];
});

/** Collapses whitespace and trims both ends. */
export const whitespace =
  test("collapses whitespace and trims both ends", (t) => {
    const reader = t.owner("Ada");
    const view = ConversationView({ text: "  Lunch\n\non   Friday?\t" });
    return [
      reader.sees(view.excerpt, "Lunch on Friday?"),
    ];
  });

/** Keeps the last complete word and its punctuation. */
export const word =
  test("keeps the last complete word and its punctuation", (t) => {
    const reader = t.owner("Ada");
    const view = ConversationView({
      text:
        "Where should we go for the team lunch on Friday, and who is booking it?",
    });
    return [
      reader.sees(
        view.excerpt,
        "Where should we go for the team lunch on Friday,…",
      ),
      reader.sees(view.excerpt, (text) => text.length <= 50),
    ];
  });

/** Omits a partially visible word. */
export const within = test("omits a partially visible word", (t) => {
  const reader = t.owner("Ada");
  const view = ConversationView({
    text:
      "Where should we go for the team lunch on Friday afternoon, and who books?",
  });
  return [
    reader.sees(
      view.excerpt,
      "Where should we go for the team lunch on Friday…",
    ),
  ];
});

/** Keeps a word ending at character forty-nine. */
export const atCut =
  test("keeps a word ending at character forty-nine", (t) => {
    const reader = t.owner("Ada");
    const view = ConversationView({
      text: "aaaa aaaa aaaa aaaa aaaa aaaa aaaa aaaa aaaa bbbb cccc",
    });
    return [
      reader.sees(
        view.excerpt,
        "aaaa aaaa aaaa aaaa aaaa aaaa aaaa aaaa aaaa bbbb…",
      ),
    ];
  });

/** Cuts a long first word. */
export const longWord = test("cuts a long first word", (t) => {
  const reader = t.owner("Ada");
  const view = ConversationView({
    text:
      "yyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyy",
  });
  return [
    reader.sees(
      view.excerpt,
      "yyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyy…",
    ),
  ];
});

/** Keeps every emoji whole. */
export const scalar = test("keeps every emoji whole", (t) => {
  const reader = t.owner("Ada");
  const view = ConversationView({
    text:
      "😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺",
  });
  return [
    reader.sees(
      view.excerpt,
      "😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺😺…",
    ),
  ];
});

/** Leaves distinct names unmarked. */
export const distinct = test("leaves distinct names unmarked", (t) => {
  const reader = t.owner("Ada");
  const view = ConversationView({
    people: [{
      principal: "did:key:z6MkAdaLovelaceAAAAAA",
      name: "Ada Lovelace",
    }, {
      principal: "did:key:z6MkGraceHopperCCCCCC",
      name: "Grace Hopper",
    }],
  });
  return [
    reader.sees(view.marks, [{
      principal: "did:key:z6MkAdaLovelaceAAAAAA",
      mark: "",
    }, { principal: "did:key:z6MkGraceHopperCCCCCC", mark: "" }]),
  ];
});

/** Marks both matching names and leaves the third alone. */
export const duplicate =
  test("marks both matching names and leaves the third alone", (t) => {
    const reader = t.owner("Ada");
    const view = ConversationView({
      people: [{
        principal: "did:key:z6MkAdaLovelaceAAAAAA",
        name: "Ada Lovelace",
      }, {
        principal: "did:key:z6MkAdaLovelaceBBBBBB",
        name: "Ada Lovelace",
      }, {
        principal: "did:key:z6MkGraceHopperCCCCCC",
        name: "Grace Hopper",
      }],
    });
    return [
      reader.sees(view.marks, [
        { principal: "did:key:z6MkAdaLovelaceAAAAAA", mark: "…AAAAAA" },
        { principal: "did:key:z6MkAdaLovelaceBBBBBB", mark: "…BBBBBB" },
        { principal: "did:key:z6MkGraceHopperCCCCCC", mark: "" },
      ]),
    ];
  });

/** Compares names without case or surrounding spaces. */
export const folded =
  test("compares names without case or surrounding spaces", (t) => {
    const reader = t.owner("Ada");
    const view = ConversationView({
      people: [{
        principal: "did:key:z6MkAdaLovelaceAAAAAA",
        name: "Ada Lovelace",
      }, {
        principal: "did:key:z6MkAdaLovelaceBBBBBB",
        name: "  ada lovelace ",
      }],
    });
    return [
      reader.sees(view.marks, [{
        principal: "did:key:z6MkAdaLovelaceAAAAAA",
        mark: "…AAAAAA",
      }, { principal: "did:key:z6MkAdaLovelaceBBBBBB", mark: "…BBBBBB" }]),
    ];
  });

/** Leaves absent and blank names unmarked. */
export const unnamed = test("leaves absent and blank names unmarked", (t) => {
  const reader = t.owner("Ada");
  const view = ConversationView({
    people: [{ principal: "did:key:z6MkAdaLovelaceAAAAAA" }, {
      principal: "did:key:z6MkAdaLovelaceBBBBBB",
      name: "  ",
    }],
  });
  return [
    reader.sees(view.marks, [{
      principal: "did:key:z6MkAdaLovelaceAAAAAA",
      mark: "",
    }, { principal: "did:key:z6MkAdaLovelaceBBBBBB", mark: "" }]),
  ];
});

/** Missing and negative requests select no messages. */
export const nonpositive =
  test("leaves an empty window at the requested end", (t) => {
    const reader = t.owner("Ada");
    const missing = ConversationView({ length: 10 });
    const negative = ConversationView({ length: 10, count: -1, newest: false });
    return [
      reader.sees(missing.size, 0),
      reader.sees(negative.size, 0),
      reader.sees(missing.window, {
        start: 10,
        end: 10,
        hasOlder: true,
        hasNewer: false,
      }),
      reader.sees(negative.window, {
        start: 0,
        end: 0,
        hasOlder: false,
        hasNewer: true,
      }),
    ];
  });

/** LANG-117 matches one whole Unicode emoji, including composed sequences. */
export const emoji =
  test("rejects concatenated emoji, incomplete flags and trailing text", (t) => {
    const ada = t.owner("Ada");
    const family = ConversationView({ text: "👩‍👩‍👧‍👦" });
    const flag = ConversationView({ text: "🇨🇭" });
    const half = ConversationView({ text: "🇨" });
    const two = ConversationView({ text: "👍❤️" });
    const text = ConversationView({ text: "👍 done" });
    return [
      ada.sees(family.validReaction, true),
      ada.sees(flag.validReaction, true),
      ada.sees(half.validReaction, false),
      ada.sees(two.validReaction, false),
      ada.sees(text.validReaction, false),
    ];
  });
