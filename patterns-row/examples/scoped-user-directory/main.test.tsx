/** Checks shared rows through the viewer's pointer and the directory. */

import { test } from "@commonfabric/pattern-language/test";

import ScopedUserDirectory from "./main.tsx";

/** Joining creates a row that can be renamed through the same link. */
export const linked =
  test("renames a shared entry through the viewer's pointer", (t) => {
    const owner = t.owner("Ada");
    const app = ScopedUserDirectory({});
    return [
      owner.sees(app.userCount, 0),
      owner.sees(app.myDisplayName, undefined),
      owner.sees(app.me, undefined),
      owner.sends(app.joinAs, { name: "Alex" }),
      owner.sees(app.userCount, 1),
      owner.sees(app.myDisplayName, "Alex"),
      owner.sees(app.names, ["Alex"]),
      owner.sees(app.holdsLatest, true),
      owner.sends(app.rename, { name: "Alexander" }),
      owner.sees(app.names, ["Alexander"]),
      owner.sees(app.holdsLatest, true),
      owner.sees(app.myDisplayName, "Alexander"),
    ];
  });

/** Equal names and repeat joins must keep each viewer's pointer independent. */
export const namesakes =
  test("keeps distinct rows for two viewers with one name", (t) => {
    const owner = t.owner("Ada");
    const writer = t.writer("Ben");
    const reader = t.reader("Cam");
    const stranger = t.stranger("Dee");
    const app = ScopedUserDirectory({});
    return [
      owner.sends(app.joinAs, { name: "  " }),
      writer.sends(app.rename, { name: "Too early" }),
      owner.sees(app.userCount, 0),
      owner.sends(app.joinAs, { name: "  Alex  " }),
      writer.sees(app.myDisplayName, undefined),
      writer.sees(app.me, undefined),
      writer.sends(app.joinAs, { name: "Alex" }),
      owner.sees(app.holdsLatest, false),
      writer.sees(app.holdsLatest, true),
      reader.sees(app.names, ["Alex", "Alex"]),
      writer.sends(app.rename, { name: "  Blair  " }),
      owner.sees(app.myDisplayName, "Alex"),
      writer.sees(app.myDisplayName, "Blair"),
      owner.sends(app.joinAs, { name: "Chris" }),
      owner.sees(app.holdsLatest, true),
      writer.sees(app.holdsLatest, false),
      owner.sends(app.rename, { name: "  " }),
      reader.sees(app.names, ["Alex", "Blair", "Chris"]),
      owner.sends(app.rename, { name: "Casey" }),
      reader.sees(app.names, ["Alex", "Blair", "Casey"]),
      reader.sees(app.myDisplayName, undefined),
      reader.sends(app.joinAs, { name: "Cam" }).refused("policy"),
      reader.sends(app.rename, { name: "Cam" }).refused("policy"),
      stranger.sends(app.joinAs, { name: "Dee" }).refused("not-found"),
      owner.sees(app.userCount, 3),
      owner.sees(app.myDisplayName, "Casey"),
      writer.sees(app.myDisplayName, "Blair"),
    ];
  });
