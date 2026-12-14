/** Exercises shared edits and versioned comments across principals. */

import {
  button,
  control,
  field,
  test,
} from "@commonfabric/pattern-language/test";

import Note from "./note.tsx";

/** Another writer sees both the edit and the rebased comment. */
export const anchors =
  test("moves a comment with its selected passage", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const note = Note({});
    return [
      ada.sees(note.version, 0),
      ada.sends(note.editContent, { detail: { value: "Tea and cake" } }),
      ben.sees(note.content, "Tea and cake"),
      ben.sees(note.version, 1),
      ada.sends(
        note.selectText,
        ({ read }) => ({
          from: 8,
          to: 12,
          version: read(note.version),
          hasUnconfirmedBefore: false,
        }),
      ),
      ada.sends(note.addComment, { body: "  Dessert " }),
      ben.sees(note.comments, [{
        id: 1,
        from: 8,
        to: 12,
        body: "Dessert",
        resolved: false,
      }]),
      ben.sends(note.prepend, { text: "Menu\n" }),
      ada.sees(note.version, 2),
      ada.sees(note.content, "Menu\nTea and cake"),
      ada.sees(note.comments, [{ id: 1, from: 13, to: 17 }]),
      ada.fills(control("blockquote", "cake", note), ""),
      ada.sends(note.selectText, {
        from: 0,
        to: 3,
        version: 1,
        hasUnconfirmedBefore: false,
      }),
      ada.sends(note.addComment, { body: "Drink" }),
      ben.sees(note.comments, [{ from: 13, to: 17 }, { from: 0, to: 8 }]),
    ];
  });

/** Only the signed author can remove a discussion, including its replies. */
export const permissions =
  test("protects authorship and removes replies with the thread", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const cam = t.reader("Cam");
    const note = Note({});
    return [
      ben.sends(note.editContent, { detail: { value: "Tea and cake" } }),
      cam.sends(note.editContent, { detail: { value: "" } }).refused("policy"),
      ben.sends(note.selectText, {
        from: 0,
        to: 3,
        version: 1,
        hasUnconfirmedBefore: false,
      }),
      ben.sends(note.addComment, { body: "Drink" }),
      ada.lacks(button("Delete", note)),
      ada.sends(note.deleteComment, { id: 1 }).refused("handler"),
      cam.sends(note.setResolved, { id: 1, resolved: true }).refused("policy"),
      ada.sends(note.replyToComment, { id: 1, body: " " }).refused("handler"),
      ada.presses(button("Reply", note)),
      ada.fills(field("Reply", note), " Green "),
      ada.presses(button("Post reply", note)),
      ada.fills(control("comment", "Green", note), ""),
      cam.fills(control("comment", "Green", note), ""),
      cam.lacks(field("Reply", note)),
      ben.sees(note.replies, [{ id: 1, body: "Green" }]),
      ada.sends(note.setResolved, { id: 1, resolved: true }),
      cam.sees(note.comments, [{
        body: "Drink",
        resolved: true,
        from: 0,
        to: 3,
      }]),
      ben.sends(note.setResolved, { id: 1, resolved: false }),
      ada.sees(note.comments, [{ resolved: false }]),
      ben.presses(button("Delete", note)),
      ada.sees(note.comments, []),
      ada.sees(note.replies, []),
      cam.lacks(control("comment", "Green", note)),
      ada.sends(note.replyToComment, { id: 1, body: "Late" }).refused(
        "handler",
      ),
      cam.sees(note.content, "Tea and cake"),
    ];
  });

/** Local pending edits and selections stay with the tab that made them. */
export const selection =
  test("requires a confirmed selection in the posting session", (t) => {
    const ada = t.owner("Ada");
    const second = ada.session("Second");
    const note = Note({});
    return [
      ada.sends(note.editContent, { detail: { value: "Tea" } }),
      ada.sends(note.selectText, {
        from: 0,
        to: 3,
        version: 1,
        hasUnconfirmedBefore: true,
      }),
      ada.sends(note.addComment, { body: "Pending" }).refused("handler"),
      ada.sends(note.selectText, {
        from: 0,
        to: 3,
        version: 1,
        hasUnconfirmedBefore: false,
      }),
      second.sends(note.addComment, { body: "Other tab" }).refused("handler"),
      ada.sends(note.addComment, { body: " " }).refused("handler"),
      second.sees(note.comments, []),
      ada.fills(field("Comment", note), " Tea time "),
      ada.presses(button("Post comment", note)),
      second.sees(note.comments, [{ id: 1, body: "Tea time", from: 0, to: 3 }]),
      ada.sends(note.addComment, { body: "Again" }).refused("handler"),
    ];
  });

/** Titles and summaries follow the shared source, including both truncation rules. */
export const headings =
  test("edits the title and indexes the first 200 characters", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const note = Note({});
    return [
      ada.fills(field("Note title", note), "Menu"),
      ben.sees(note.title, "Menu"),
      ben.sends(note.setTitle, { title: "Lunch" }),
      ada.sees(note.title, "Lunch"),
      ada.sends(note.editContent, { detail: { value: "  " } }),
      ben.sees(note.summary, ""),
      ada.sends(note.editContent, { detail: { value: "  Tea  " } }),
      ben.sees(note.summary, "Tea"),
      ben.sends(note.editContent, {
        detail: {
          value:
            "word word word word word word word word word word word word word word word word word word word word word word word word word word word word word word word word word word word word word word word word word word word word word word word word word word",
        },
      }),
      ada.sees(
        note.summary,
        "word word word word word word word word word word word word word word word word word word word word word word word word word word word word word word word word word word word word word word word word...",
      ),
      ada.sends(note.editContent, {
        detail: {
          value:
            "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx",
        },
      }),
      ben.sees(
        note.summary,
        "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx...",
      ),
    ];
  });
