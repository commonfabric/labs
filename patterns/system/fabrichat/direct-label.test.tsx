/** Checks how the directory labels untitled direct rooms. */

import { test } from "@commonfabric/pattern-language/test";

import { RoomDirectory } from "./directory.tsx";

/** The record keeps the full counterpart even when its label is abbreviated. */
export const labels =
  test("shortens long addresses and shows short addresses in full", (t) => {
    const reader = t.owner("Alice");
    const first = RoomDirectory({
      owner: reader,
      memberships: [
        {
          kind: "direct",
          state: "saved",
          revision: "d",
          since: 1,
          counterpart:
            "did:key:z6MkTestFabriChatDirectLabe1CounterpartKeyXyzAbcd9",
        },
      ],
    });
    const both = RoomDirectory({
      owner: reader,
      memberships: [
        {
          kind: "direct",
          state: "saved",
          revision: "d",
          since: 1,
          counterpart:
            "did:key:z6MkTestFabriChatDirectLabe1CounterpartKeyXyzAbcd9",
        },
        {
          kind: "direct",
          state: "saved",
          revision: "b",
          since: 2,
          counterpart: "did:key:z6MkBob",
        },
      ],
    });
    return [
      reader.sees(first.rooms, [{
        label: "With did:key:…bcd9",
        counterpart:
          "did:key:z6MkTestFabriChatDirectLabe1CounterpartKeyXyzAbcd9",
      }]),
      reader.sees(both.rooms, [{ label: "With did:key:z6MkBob" }, {
        label: "With did:key:…bcd9",
      }]),
    ];
  });
