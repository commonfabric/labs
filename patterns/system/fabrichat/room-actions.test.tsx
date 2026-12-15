/** Checks the room's explicit participant list. */

import { control, test } from "@commonfabric/pattern-language/test";

import { FabriChat } from "./main.tsx";

/** A room shows joined participants, including those who have never posted. */
export const participants =
  test("scopes participants to this room and has no member picker", (t) => {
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
      ada.lacks(control("cf-principal-input", "", room)),
      bea.lacks(control("cf-principal-input", "", room)),
      bea.sends(room.left, undefined),
      ada.sees(room.participants, []),
    ];
  });

/** A join accepts no supplied identity, and requires a verified Home profile. */
export const join =
  test("leaves participants untouched on a missing or unverified profile", (t) => {
    const ada = t.owner("Ada");
    const bea = t.writer("Bea");
    const reader = t.reader("Reader");
    const empty = FabriChat({ attachments: [] });
    const forged = FabriChat({
      attachments: [],
      profile: { principal: bea, name: "Forged" },
    });
    return [
      ada.sends(empty.joinAsViewer, undefined),
      ada.sees(empty.participants, []),
      bea.sends(forged.joinAsViewer, undefined),
      bea.sends(forged.joinAsViewer, undefined),
      reader.sends(forged.joinAsViewer, undefined).refused("policy"),
      ada.sees(forged.participants, []),
    ];
  });
