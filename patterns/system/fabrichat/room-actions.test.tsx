/** Checks the room's explicit participant list. */

import {
  button,
  control,
  field,
  test,
} from "@commonfabric/pattern-language/test";

import { ProfileFixture as Profile } from "./profile.fixture.tsx";
import { FabriChat } from "./main.tsx";

/** A room shows joined participants, including those who have never posted. */
export const participants =
  test("only an owner picks people, and leaving removes the participant", (t) => {
    const ada = t.owner("Ada");
    const bea = t.writer("Bea");
    const room = FabriChat({
      attachments: [],
      members: [
        { room: "another", actor: ada, name: "Ada" },
        { room: "studio", actor: bea, name: "Bea" },
      ],
    });
    return [
      ada.sees(room.participants, [{ name: "Bea" }]),
      bea.sees(room.participants, [{ name: "Bea" }]),
      ada.sees(control("cf-person-input", "", room).count, 1),
      bea.lacks(control("cf-person-input", "", room)),
      bea.presses(button("Leave", room)),
      ada.sees(room.participants, []),
    ];
  });

export const leaveAsReader =
  test("a reader can leave after joining the roster", (t) => {
    const ada = t.owner("Ada");
    const ben = t.reader("Ben");
    const room = FabriChat({
      attachments: [],
      members: [
        { room: "studio", actor: ben, name: "Ben" },
        { room: "studio", actor: ada, name: "Ada" },
      ],
    });
    return [
      ben.presses(button("Leave", room)),
      ada.sees(room.participants, [{ name: "Ada" }]),
    ];
  });

/** A join accepts no supplied identity, and requires a verified Home profile. */
export const join =
  test("leaves participants untouched on a missing or unverified profile", (t) => {
    const ada = t.owner("Ada");
    const bea = t.writer("Bea");
    const reader = t.reader("Reader");
    const empty = FabriChat({ attachments: [] });
    const adaProfile = Profile({});
    const room = FabriChat({
      attachments: [],
      profile: adaProfile,
    });
    return [
      ada.sends(adaProfile.rename, { displayName: "Ada" }),
      ada.sends(empty.joinAsViewer, undefined),
      ada.sees(empty.participants, []),
      bea.sends(room.joinAsViewer, undefined),
      reader.sends(room.joinAsViewer, undefined),
      ada.sees(room.participants, []),
      ada.sends(room.joinAsViewer, undefined),
      ada.sees(room.participants, [{ name: "Ada" }]),
      ada.sends(adaProfile.rename, { displayName: "Ada L." }),
      bea.sees(room.participants, [{ name: "Ada L." }]),
    ];
  });

/** Switching directly between thread roots keeps the thread panel active and remounts its scroller. */
export const threadSwitch =
  test("switches directly from one thread root to another", (t) => {
    const ada = t.owner("Ada");
    const room = FabriChat({
      attachments: [],
      messages: [
        {
          room: "studio",
          stamp: "10:00",
          sent: 1,
          replies: 0,
          edited: false,
          status: "live",
        },
        {
          room: "studio",
          stamp: "10:01",
          sent: 2,
          replies: 1,
          edited: false,
          status: "live",
        },
      ],
    });
    return [
      ada.lacks(button("Close thread", room)),
      ada.lacks(field("Thread reply", room)),
      ada.presses(button("0 replies", room)),
      ada.fills(field("Thread reply", room), "Draft for first"),
      ada.presses(button("1 reply", room)),
      ada.fills(field("Thread reply", room), "Draft for second"),
      ada.presses(button("0 replies", room)),
      ada.fills(field("Thread reply", room), "Back on first"),
    ];
  });

/** A quote selected before a deletion stays in its viewer's composer. */
export const deletedQuote =
  test("names a deleted message in another viewer's quote preview", (t) => {
    const ada = t.owner("Ada");
    const bea = t.writer("Bea");
    const profile = Profile({});
    const room = FabriChat({ attachments: [], profile });
    return [
      ada.sends(profile.rename, { displayName: "Ada" }),
      ada.fills(field("Message", room), "Bring basil."),
      ada.presses(button("Send", room)),
      bea.sees(room.quoted, ""),
      bea.presses(button("Quote", room)),
      bea.sees(room.quoted, "Bring basil."),
      ada.presses(button("Delete", room)),
      ada.presses(button("Delete message and keep author name", room)),
      bea.sees(room.quoted, "Message deleted"),
    ];
  });
