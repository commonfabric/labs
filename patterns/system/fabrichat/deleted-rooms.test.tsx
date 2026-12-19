/** Checks membership ordering and the catalog's deleted view. */

import { test } from "@commonfabric/pattern-language/test";

import { RoomDirectory } from "./directory.tsx";

/** Equal timestamps put the most recently listed conversation first. */
export const newest =
  test("orders both lists by time and breaks ties by admission order", (t) => {
    const alice = t.owner("Alice");
    const peer = t.writer("Bob");
    const directory = RoomDirectory({
      owner: alice,
      memberships: [
        {
          kind: "direct",
          state: "saved",
          counterpart: "did:key:z6MkBob",
          revision: "d",
          since: 100,
        },
        { kind: "group", state: "saved", revision: "g", since: 100 },
      ],
    });
    return [
      alice.sees(directory.rooms, [{ kind: "group", revision: "g" }, {
        kind: "direct",
        revision: "d",
        counterpart: "did:key:z6MkBob",
      }]),
      alice.sees(directory.deletedRooms, []),
      peer.sees(directory.rooms, []),
      peer.sees(directory.deletedRooms, []),
    ];
  });

/** An archived membership can still identify a deleted room. */
export const gone =
  test("retains the last membership even after deletion", (t) => {
    const alice = t.owner("Alice");
    const peer = t.writer("Bob");
    const groupGone = RoomDirectory({
      owner: alice,
      memberships: [
        {
          kind: "direct",
          state: "saved",
          counterpart: "did:key:z6MkBob",
          revision: "d",
          since: 100,
        },
        {
          kind: "group",
          state: "saved",
          revision: "g",
          since: 100,
          catalog: { state: "deleted", kind: "fabrichat-room", revision: "g2" },
        },
      ],
    });
    const bothGone = RoomDirectory({
      owner: alice,
      memberships: [
        {
          kind: "direct",
          state: "archived",
          counterpart: "did:key:z6MkBob",
          revision: "d",
          since: 100,
          catalog: { state: "deleted", kind: "fabrichat-room", revision: "d2" },
        },
        {
          kind: "group",
          state: "saved",
          revision: "g",
          since: 100,
          catalog: { state: "deleted", kind: "fabrichat-room", revision: "g2" },
        },
      ],
    });
    return [
      alice.sees(groupGone.rooms, [{
        kind: "direct",
        counterpart: "did:key:z6MkBob",
      }]),
      alice.sees(groupGone.deletedRooms, [{ kind: "group", revision: "g2" }]),
      alice.sees(bothGone.rooms, []),
      alice.sees(bothGone.deletedRooms, [{ kind: "group", revision: "g2" }, {
        kind: "direct",
        counterpart: "did:key:z6MkBob",
        revision: "d2",
      }]),
      peer.sees(groupGone.rooms, []),
      peer.sees(bothGone.deletedRooms, []),
    ];
  });
