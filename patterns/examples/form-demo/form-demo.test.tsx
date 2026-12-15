/**
 * Exercises directory cards and the form through their rendered controls.
 * A fill on a read-only element checks for one matching accessible name.
 * Only fields with input or change bindings receive a new value.
 */

import {
  button,
  control,
  field,
  test,
} from "@commonfabric/pattern-language/test";

import Directory, { EditPerson } from "./main.tsx";

/** Duplicate cards are removed separately, even when every displayed field agrees. */
export const directory =
  test("creates, dismisses, edits and removes cards", (t) => {
    const owner = t.owner("Ann");
    const d = Directory({});
    return [
      // Seed Ada and Grace through the form so both are actual directory rows.
      owner.presses(button("+ Add Person")),
      owner.fills(field("Name"), "Ada"),
      owner.fills(field("Email"), "ada@example.com"),
      owner.fills(control("combobox", "Role"), "admin"),
      owner.presses(control("form", "Create")),
      owner.presses(button("+ Add Person")),
      owner.fills(field("Name"), "Grace"),
      owner.fills(field("Email"), "grace@example.com"),
      owner.presses(control("form", "Create")),
      owner.sees(d.people, [{
        name: "Ada",
        email: "ada@example.com",
        role: "admin",
      }, { name: "Grace", email: "grace@example.com", role: "user" }]),
      owner.sees(d.name, "People Directory (2)"),
      owner.fills(control("status", "2 people"), ""),
      owner.fills(control("note", "ada@example.com"), ""),
      owner.fills(control("note", "grace@example.com"), ""),
      owner.sees(d.badges, ["primary", "neutral"]),
      owner.lacks(
        control("status", "No people yet. Click Add Person to create one!"),
      ),
      owner.sees(d.modalOpen, false),

      owner.presses(button("+ Add Person")),
      owner.sees(d.modalOpen, true),
      owner.sees(d.title, "Add Person"),
      owner.fills(control("dialog", "Add Person"), ""),
      owner.fills(button("Create"), ""),
      owner.sees(d.nameDraft, ""),
      owner.presses(button("Cancel")),
      owner.sees(d.modalOpen, false),
      owner.sees(d.people, (rows) => rows.length === 2),
      owner.lacks(control("form", "Create")),
      owner.lacks(control("form", "Save")),

      // Activate the form's submit event directly, as the source test does for a blank card.
      owner.presses(button("+ Add Person")),
      owner.presses(control("form", "Create")),
      owner.sees(d.modalOpen, false),
      owner.sees(d.people, [{ name: "Ada" }, { name: "Grace" }, {
        name: "",
        email: "",
      }]),
      owner.fills(button("Edit (unnamed) 3"), ""),
      owner.sees(d.name, "People Directory (3)"),

      owner.presses(button("Edit Ada 1")),
      owner.sees(d.modalOpen, true),
      owner.fills(control("dialog", "Edit Person"), ""),
      owner.fills(button("Save"), ""),
      owner.sees(d.nameDraft, "Ada"),
      owner.presses(button("Dismiss")),
      owner.sees(d.modalOpen, false),
      owner.sees(d.title, "Add Person"),
      owner.presses(button("Edit Ada 1")),
      owner.fills(field("Email"), "ada@new.example"),
      owner.sees(d.people, [{ email: "ada@example.com" }, { name: "Grace" }, {
        name: "",
      }]),
      owner.presses(control("form", "Save")),
      owner.sees(d.modalOpen, false),
      owner.sees(d.people, [
        { name: "Ada", email: "ada@new.example", role: "admin" },
        { name: "Grace", email: "grace@example.com", role: "user" },
        { name: "", email: "", role: "user" },
      ]),
      owner.fills(control("note", "ada@new.example"), ""),
      owner.lacks(control("note", "ada@example.com")),
      owner.sees(d.title, "Add Person"),

      owner.presses(button("Delete Grace 2")),
      owner.sees(d.people, [{ name: "Ada" }, { name: "" }]),
      owner.lacks(button("Edit Grace 2")),
      owner.fills(button("Edit Ada 1"), ""),
      owner.sees(d.modalOpen, false),
      owner.presses(button("+ Add Person")),
      owner.presses(control("form", "Create")),
      owner.sees(d.people, [{ name: "Ada" }, { name: "" }, { name: "" }]),
      owner.presses(button("Delete (unnamed) 2")),
      owner.sees(d.people, [{ name: "Ada" }, { name: "" }]),
      owner.fills(button("Edit (unnamed) 2"), ""),
      owner.presses(button("Delete (unnamed) 2")),
      owner.fills(control("status", "1 person"), ""),
      owner.sees(d.name, "People Directory (1)"),
      owner.presses(button("Delete Ada 1")),
      owner.sees(d.people, []),
      owner.fills(control("status", "0 people"), ""),
      owner.fills(
        control("status", "No people yet. Click Add Person to create one!"),
        "",
      ),
      owner.lacks(button("Delete Ada 1")),
      owner.lacks(button("Delete (unnamed) 1")),
    ];
  });

/** A separate editor appends a person and commits or discards changes to the first. */
export const form =
  test("submits a complete draft and discards a later edit", (t) => {
    const owner = t.owner("Ann");
    const form = EditPerson({});
    return [
      owner.presses(button("+ Add Person")),
      owner.fills(field("Name"), "Ada"),
      owner.fills(field("Email"), "ada@example.com"),
      owner.fills(control("combobox", "Role"), "admin"),
      owner.presses(control("form", "Create")),

      owner.presses(button("+ Add Person")),
      owner.fills(field("Name"), "Linus"),
      owner.fills(field("Email"), "linus@example.com"),
      owner.fills(control("combobox", "Role"), "user"),
      owner.fills(button("Create"), ""),
      owner.lacks(button("Save")),
      owner.presses(control("form", "Create")),
      owner.sees(form.people, [{ name: "Ada" }, {
        name: "Linus",
        email: "linus@example.com",
        role: "user",
      }]),
      owner.sees(form.modalOpen, false),

      owner.presses(button("Edit Ada 1")),
      owner.fills(field("Email"), "ada@new.example"),
      owner.fills(button("Save"), ""),
      owner.lacks(button("Create")),
      owner.presses(control("form", "Save")),
      owner.sees(form.people, [{
        name: "Ada",
        email: "ada@new.example",
        role: "admin",
      }, { name: "Linus" }]),
      owner.sees(form.title, "Add Person"),
      owner.sees(form.modalOpen, false),
      owner.presses(button("Edit Ada 1")),
      owner.fills(field("Email"), "ada@discarded.example"),
      owner.presses(button("Cancel")),
      owner.sees(form.people, [{ name: "Ada", email: "ada@new.example" }, {
        name: "Linus",
      }]),
      owner.sees(form.title, "Add Person"),
      owner.sees(form.modalOpen, false),
      owner.sees(form.emailDraft, ""),
      owner.presses(button("Edit Ada 1")),
      owner.sees(form.emailDraft, "ada@new.example"),
      owner.presses(button("Cancel")),
    ];
  });

/** Each session keeps its own draft until the form changes a shared row. */
export const sessions =
  test("isolates unfinished edits from other participants", (t) => {
    const owner = t.owner("Ann");
    const writer = t.writer("Bob");
    const reader = t.reader("Cam");
    const directory = Directory({});
    return [
      owner.presses(button("+ Add Person")),
      owner.fills(field("Name"), "Ada"),
      owner.fills(field("Email"), "ada@example.com"),
      writer.sees(directory.modalOpen, false),
      writer.lacks(field("Name")),
      writer.sees(directory.nameDraft, ""),
      writer.sees(directory.emailDraft, ""),
      reader.sees(directory.people, []),
      owner.presses(control("form", "Create")),
      reader.sees(directory.people, [{
        name: "Ada",
        email: "ada@example.com",
        role: "user",
      }]),
      writer.presses(button("Edit Ada 1")),
      writer.fills(field("Email"), "ada@new.example"),
      owner.sees(directory.modalOpen, false),
      owner.sees(directory.people, [{ name: "Ada", email: "ada@example.com" }]),
      writer.presses(control("form", "Save")),
      owner.sees(directory.people, [{ name: "Ada", email: "ada@new.example" }]),
      reader.sees(directory.people, [{
        name: "Ada",
        email: "ada@new.example",
      }]),
    ];
  });
