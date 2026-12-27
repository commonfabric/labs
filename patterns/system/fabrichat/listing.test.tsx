/** Checks listing decisions against both the personal and catalog views. */

import { button, test } from "@commonfabric/pattern-language/test";

import { RoomDirectory } from "./directory.tsx";
import { Edits } from "./edit.fixture.tsx";
import { Delivery } from "./starts.fixture.tsx";

/** Two posts made in the same second can have independent edits. */
export const editing =
  test("keeps the editor open when another row is edited", (t) => {
    const ada = t.owner("Ada");
    const tab = ada.session("Other tab");
    const editor = Edits({
      messages: [
        {
          room: "studio",
          stamp: "One",
          status: "live",
          edited: false,
          sent: 1,
          replies: 0,
        },
        {
          room: "studio",
          stamp: "Two",
          status: "live",
          edited: false,
          sent: 1,
          replies: 0,
        },
      ],
    });
    return [
      ada.sends(editor.open, { index: 0, text: "First edit" }),
      tab.sends(editor.open, { index: 1, text: "Second edit" }),
      ada.sees(editor.editing, "One"),
      ada.sends(editor.complete, { index: 1 }),
      ada.sees(editor.rows, [{ edited: false }, { edited: true }]),
      ada.sees(editor.editing, "One"),
      ada.sees(editor.revision, "First edit"),
      tab.sees(editor.editing, "Two"),
      ada.sends(editor.complete, { index: 0 }),
      ada.sees(editor.editing, undefined),
      ada.sees(editor.revision, undefined),
      tab.sees(editor.revision, "Second edit"),
    ];
  });

/** A room write has no path to the owner's shortcuts or membership choices. */
export const ifListed =
  test("keeps unlisted and forgotten rooms hidden after a write", (t) => {
    const ada = t.owner("Ada");
    const manager = Delivery({
      proposals: [{ session: 0, title: "Forgotten", direct: false }],
    });
    const directory = RoomDirectory({
      owner: ada,
      memberships: [
        {
          kind: "group",
          state: "archived",
          since: 2,
          title: "Retitled",
          revision: "forgotten",
        },
        {
          kind: "group",
          state: "saved",
          since: 3,
          title: "Unlisted",
          revision: "unlisted",
          catalogRevision: "gone",
        },
        {
          kind: "group",
          state: "saved",
          since: 1,
          title: "Listed",
          revision: "saved",
        },
      ],
    });
    const room = Edits({
      messages: [{
        room: "studio",
        stamp: "Now",
        status: "live",
        edited: false,
        sent: 1,
        replies: 0,
      }],
    });
    return [
      ada.sends(manager.prepareNext, undefined),
      ada.sees(manager.rooms, []),
      ada.sees(directory.rooms, [{ title: "Listed" }]),
      ada.sends(manager.created, {
        root: "cf://localhost/forgotten/~root",
        subjects: [],
      }),
      ada.sees(manager.rooms, [{ title: "Forgotten" }]),
      ada.presses(button("Remove from list", manager)),
      ada.sees(manager.rooms, []),
      ada.sends(room.complete, { index: 0 }),
      ada.sees(room.rows, [{ edited: true }]),
      ada.sees(manager.rooms, []),
      ada.sends(manager.created, {
        root: "cf://localhost/forgotten/~root",
        subjects: [],
      }),
      ada.sees(manager.rooms, []),
      ada.sees(manager.selected, undefined),
      ada.sees(manager.requests, [{ root: "cf://localhost/forgotten/~root" }]),
      ada.sees(directory.rooms, [{ title: "Listed" }]),
      ada.sees(directory.deletedRooms, []),
    ];
  });
