/** Checks the manager's authority independently of the shell's creation run. */
import { test } from "@commonfabric/pattern-language/test";
import { FabriChatManager } from "./manager.tsx";
import { Placements } from "./placement.tsx";

/** No callback can invent a room without an outstanding, reviewed proposal. */
export const start =
  test("refuses a forged callback and a start without a verified profile", (t) => {
    const ada = t.owner("Ada");
    const bea = t.writer("Bea");
    const manager = FabriChatManager({
      root: "source",
      titleInput: 1,
      directInput: 2,
      linked: [],
    });
    const rooms = Placements({ rooms: [] });
    return [
      ada.sees(rooms.titles, []),
      ada.sees(manager.rooms, []),
      bea.sends(manager.created, {
        root: "cf://localhost/untrusted/~root",
        subjects: [],
      }).refused("policy"),
      ada.sends(manager.created, {
        root: "cf://localhost/untrusted/~root",
        subjects: [],
      }).refused("handler"),
      ada.sends(manager.prepare, { direct: false }).refused("handler"),
      ada.sees(manager.rooms, []),
    ];
  });
