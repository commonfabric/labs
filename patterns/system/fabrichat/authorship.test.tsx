/** Changes a message through controls the room does not offer its member. */

import { button, test } from "@commonfabric/pattern-language/test";

import { Open } from "./authorship.fixture.tsx";
import { People } from "./people.fixture.tsx";

/** The author makes the same gestures last, so the refusals name the member. */
export const others =
  test("lets only the author edit or delete a message", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const people = People({});
    const room = Open({ profile: people });
    return [
      ada.sends(people.rename, { displayName: "Ada" }),
      ben.sends(people.rename, { displayName: "Ben" }),
      ada.sends(room.write, "Hello"),
      ada.presses(button("Send", room)),
      ben.sends(
        room.select,
        ({ read }) => ({ target: read(room.messages)[0], mode: "edit" }),
      ).refused("handler"),
      ben.sends(room.revise, "Changed"),
      ben.presses(button("Save", room)).refused("handler"),
      ben.sends(
        room.select,
        ({ read }) => ({ target: read(room.messages)[0], mode: "delete" }),
      ),
      ben.presses(button("Delete", room)).refused("handler"),
      ben.sees(room.messages, [{
        body: { name: "Ada", text: "Hello" },
        status: "live",
        edited: false,
      }]),
      ada.sends(
        room.select,
        ({ read }) => ({ target: read(room.messages)[0], mode: "edit" }),
      ),
      ada.sends(room.revise, "Hello, all"),
      ada.presses(button("Save", room)),
      ben.sees(room.messages, [{
        body: { name: "Ada", text: "Hello, all" },
        status: "live",
        edited: true,
      }]),
      ada.sends(
        room.select,
        ({ read }) => ({ target: read(room.messages)[0], mode: "delete" }),
      ),
      ada.presses(button("Delete", room)),
      ben.sees(room.messages, [{ body: { text: "" }, status: "deleted" }]),
    ];
  });
