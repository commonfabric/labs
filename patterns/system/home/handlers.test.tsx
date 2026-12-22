/** Checks the owner requirement on the handlers behind Home's controls. */

import { test } from "@commonfabric/pattern-language/test";

import { Directory } from "./directory.fixture.tsx";

/** A pinned favorite sorts before every favorite added earlier. */
export const ranking =
  test("moves a pinned favorite to the top and tags only one row", (t) => {
    const owner = t.owner("Owner");
    const home = Directory({
      owner,
      spaces: [{
        did: "workspace",
        name: "Office",
        membershipId: "",
        role: "",
      }],
    });
    return [
      owner.sends(home.createPiece, {
        did: "workspace",
        title: "Plan",
        task: false,
      }),
      owner.sends(home.createPiece, {
        did: "workspace",
        title: "Buy tea",
        task: true,
      }),
      owner.sends(home.createPiece, {
        did: "elsewhere",
        title: "Lost",
        task: false,
      }),
      owner.sees(home.pieces, [{ title: "Plan" }, { title: "Buy tea" }]),
      owner.sends(
        home.addFavorite,
        ({ read }) => ({ piece: read(home.pieces)[0] }),
      ),
      owner.sends(
        home.addFavorite,
        ({ read }) => ({ piece: read(home.pieces)[1] }),
      ),
      owner.sends(
        home.addFavorite,
        ({ read }) => ({ piece: read(home.pieces)[0] }),
      ),
      owner.sees(home.ranked, [{ title: "Plan" }, { title: "Buy tea" }]),
      owner.sends(home.editTag, ({ read }) => ({
        favorite: read(home.favorites)[1],
        tag: " Work ",
      })),
      owner.sends(
        home.pin,
        ({ read }) => ({ favorite: read(home.favorites)[1] }),
      ),
      owner.sees(home.ranked, [
        { title: "Buy tea", tag: "Work" },
        { title: "Plan", tag: "" },
      ]),
      owner.sends(
        home.removeFavorite,
        ({ read }) => ({ favorite: read(home.favorites)[1] }),
      ),
      owner.sees(home.ranked, [{ title: "Plan", tag: "" }]),
      owner.sees(home.pieces, [{ title: "Plan" }, { title: "Buy tea" }]),
    ];
  });

/**
 * The view hides these controls, and the handlers refuse a direct call. The
 * handlers that take a row are absent here, because a visitor can read none of
 * Home's rows and so has no reference to send.
 */
export const visitors =
  test("refuses directory changes from a visitor", (t) => {
    const owner = t.owner("Owner");
    const visitor = t.writer("Visitor");
    const home = Directory({
      owner,
      spaces: [{
        did: "workspace",
        name: "Office",
        membershipId: "",
        role: "",
      }],
    });
    return [
      visitor.sends(home.addJournalEntry, { narrative: "Hello" }).refused(
        "handler",
      ),
      visitor.sends(home.addSpace, { did: "", name: "Garden" }).refused(
        "handler",
      ),
      visitor.sends(home.setUrl, { detail: { value: "/app" } }).refused(
        "handler",
      ),
      visitor.sends(home.createPiece, {
        did: "workspace",
        title: "Plan",
        task: true,
      }).refused("handler"),
      owner.sees(home.spaces, [{ name: "Office" }]),
      owner.sees(home.pieces, []),
    ];
  });
