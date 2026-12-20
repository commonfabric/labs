/** Checks which catalog choices control a conversation's listing. */

import { test } from "@commonfabric/pattern-language/test";

import { RoomDirectory } from "./directory.tsx";

/** A missing container entry leaves the saved conversation visible. */
export const containers =
  test("hides archived containers without restoring forgotten conversations", (t) => {
    const reader = t.owner("Alice");
    const directory = RoomDirectory({
      owner: reader,
      memberships: [
        { kind: "group", state: "saved", since: 1, revision: "missing" },
        {
          kind: "group",
          state: "saved",
          since: 3,
          revision: "archived",
          container: { state: "archived" },
        },
        {
          kind: "group",
          state: "saved",
          since: 2,
          revision: "restored",
          container: { state: "saved" },
        },
        {
          kind: "group",
          state: "archived",
          since: 4,
          revision: "forgotten",
          container: { state: "saved" },
        },
      ],
    });
    return [
      reader.sees(directory.rooms, [{ revision: "restored", since: 2 }, {
        revision: "missing",
        since: 1,
      }]),
      reader.sees(directory.deletedRooms, []),
    ];
  });

/** A standalone membership follows the catalog even when it disappears. */
export const standalone =
  test("uses the standalone revision and keeps the membership title", (t) => {
    const reader = t.owner("Alice");
    const directory = RoomDirectory({
      owner: reader,
      memberships: [
        {
          kind: "group",
          state: "saved",
          since: 4,
          revision: "removed",
          catalogRevision: "a",
        },
        {
          kind: "group",
          state: "saved",
          since: 3,
          revision: "old",
          catalog: { kind: "fabrichat-room", state: "archived", revision: "b" },
        },
        {
          kind: "group",
          state: "archived",
          since: 1,
          revision: "hidden",
          catalog: {
            kind: "fabrichat-room",
            state: "saved",
            revision: "c",
            title: "Team",
          },
        },
        {
          kind: "group",
          state: "saved",
          since: 2,
          revision: "prior",
          title: "Plans",
          catalog: {
            kind: "fabrichat-room",
            state: "saved",
            revision: "d",
            title: "Work",
          },
        },
      ],
    });
    return [
      reader.sees(directory.rooms, [{ revision: "d", title: "Plans" }, {
        revision: "c",
        title: "Team",
      }]),
      reader.sees(directory.deletedRooms, []),
    ];
  });
