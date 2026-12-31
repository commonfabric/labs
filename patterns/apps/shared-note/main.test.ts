/** Exercises the note's public verbs with independent signed principals. */

import { control, field, test } from "@commonfabric/pattern-language/test";

import SharedNote from "./main.tsx";

/** Checks line boundaries, overlapping matches, and literal replacements. */
export const edits = test("edits Markdown at unambiguous passages", (t) => {
  const alice = t.owner("Alice");
  const bob = t.writer("Bob");
  const note = SharedNote({});
  return [
    alice.sees(note.title, "Untitled note"),
    bob.sees(note.content, ""),
    alice.sends(note.setTitle, { title: "Tasks" }),
    bob.sees(note.title, "Tasks"),
    alice.sends(note.appendLine, { text: "Tea\n" }),
    bob.sends(note.appendLine, { text: "Cake" }),
    alice.sends(note.prependLine, { text: "Menu\n" }),
    alice.sends(note.prependLine, { text: "# Picnic" }),
    bob.sends(note.appendLine, { text: "Juice" }),
    alice.sees(note.content, "# Picnic\nMenu\nTea\nCake\nJuice"),
    alice.sends(note.replaceText, { old: "Tea", new: "$&" }),
    bob.sees(note.content, "# Picnic\nMenu\n$&\nCake\nJuice"),
    bob.sends(note.setContent, { content: "aaa" }),
    alice.sends(note.replaceText, { old: "aa", new: "b" }).refused("handler"),
    alice.sends(note.replaceText, { old: "", new: "b" }).refused("handler"),
    bob.sends(note.replaceText, { old: "z", new: "b" }).refused("handler"),
    alice.sees(note.content, "aaa"),
  ];
});

/** Two writers with the same display label still have distinct permissions. */
export const discussion =
  test("reserves deletion for the thread author", (t) => {
    const alice = t.owner("Alice");
    const bob = t.writer("Bob");
    const note = SharedNote({});
    return [
      alice.sends(note.selectAnchors, { start: "missing", end: "missing" })
        .refused("handler"),
      alice.sends(note.addComment, { quote: "", body: "  " }).refused(
        "handler",
      ),
      alice.sends(note.addComment, { quote: "", body: "First" }),
      alice.sends(note.addComment, { quote: "Cake", body: "Second" }),
      bob.sends(note.replyToComment, { id: 1, body: " " }).refused("handler"),
      bob.sends(note.replyToComment, { id: 1, body: "One" }),
      bob.sends(note.replyToComment, { id: 2, body: "Two" }),
      bob.sends(note.deleteComment, { id: 1 }).refused("handler"),
      bob.sends(note.resolveComment, { id: 1 }),
      alice.sees(note.openCount, 1),
      bob.sends(note.reopenComment, { id: 1 }),
      alice.sees(note.openCount, 2),
      alice.sends(note.deleteComment, { id: 1 }),
      bob.sees(note.openCount, 1),
      bob.sees(note.replyCount, 1),
      bob.sends(note.addComment, { quote: "", body: "Third" }),
      alice.sends(note.resolveComment, { id: 3 }),
      bob.sends(note.replyToComment, { id: 1, body: "Lost" }).refused(
        "handler",
      ),
    ];
  });

/** A nickname can match another person's name. */
export const bylines =
  test("the thread and its reply name their own writers", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const note = SharedNote({});
    return [
      ben.fills(field("Display name"), "Ada"),
      ben.sends(note.addComment, { quote: "", body: "Where?" }),
      ada.sees(note.comments, [{ authorName: "Ada" }]),
      ada.sees(control("note", "Nickname").textContent, "Nickname: Ada"),
      ben.sees(control("note", "Comment posted by").textContent, "You"),
      ada.sees(
        control("note", "Comment posted by").textContent,
        (name) =>
          name !== "Ada" && name !== "You" && name !== "Unknown author" &&
          name !== "Multiple authors" && name !== "",
      ),
      ada.sends(note.replyToComment, { id: 1, body: "Here" }),
      ada.sees(control("note", "Reply posted by").textContent, "You"),
      ben.sees(
        control("note", "Reply posted by").textContent,
        (name) =>
          name !== "Ada" && name !== "You" && name !== "Unknown author" &&
          name !== "Multiple authors" && name !== "",
      ),
    ];
  });
