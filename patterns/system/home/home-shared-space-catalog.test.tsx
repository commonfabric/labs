/** Checks Home's catalog controls against the owner and a second session. */

import { button, control, test } from "@commonfabric/pattern-language/test";

import { Home } from "./main.tsx";

/** A saved room moves between two views while each tab keeps its own filter. */
export const archive =
  test("shares archive changes across independent Home sessions", (t) => {
    const owner = t.owner("Owner");
    const second = owner.session("Second");
    const visitor = t.writer("Visitor");
    const home = Home({ owner, directory: [{ label: "Home" }] });
    return [
      visitor.lacks(control("tab", "Social spaces", home)),
      visitor.sends(home.registerSharedSpace, {
        did: "did:key:b",
        title: "Bakery",
        host: "https://example.com",
        kind: "chat",
        receipt: "",
      }).refused("handler"),
      owner.presses(control("tab", "Social spaces", home)),
      owner.lacks(button("Archive", home)),
      owner.sends(home.registerSharedSpace, {
        did: "did:key:b",
        title: "Bakery",
        host: "https://example.com",
        kind: "chat",
        receipt: "",
      }),
      owner.presses(button("Archive", home)),
      owner.lacks(button("Archive", home)),
      second.presses(control("tab", "Social spaces", home)),
      second.lacks(button("Archive", home)),
      second.presses(button("Archived", home)),
      owner.lacks(button("Restore", home)),
      second.presses(button("Restore", home)),
      second.lacks(button("Restore", home)),
      owner.presses(button("Looms", home)),
      owner.lacks(button("Archive", home)),
      owner.presses(button("All types", home)),
      owner.presses(button("Archive", home)),
      second.presses(button("Restore", home)),
    ];
  });

/** A receipt protects its registration from replay and removal. */
export const replay =
  test("preserves an archived room when registration is replayed", (t) => {
    const owner = t.owner("Owner");
    const home = Home({ owner, directory: [{ label: "Home" }] });
    return [
      owner.sends(home.registerSharedSpace, {
        did: "did:key:a",
        title: "Bakery",
        host: "https://example.com",
        kind: "chat",
        receipt: "invitation",
      }),
      owner.presses(control("tab", "Social spaces", home)),
      owner.presses(button("Archive", home)),
      owner.sends(home.registerSharedSpace, {
        did: "did:key:a",
        title: "Bakery",
        host: "https://example.com",
        kind: "chat",
        receipt: "invitation",
      }),
      owner.sends(home.registerSharedSpace, {
        did: "did:key:b",
        title: "Garden",
        host: "https://example.com",
        kind: "chat",
        receipt: "invitation",
      }),
      owner.lacks(button("Archive", home)),
      owner.sends(home.removeSharedSpace, { did: "did:key:a", revision: 2 }),
      owner.presses(button("Archived", home)),
      owner.presses(button("Restore", home)),
      owner.presses(button("Saved", home)),
      owner.presses(button("Archive", home)),
    ];
  });

/** Only the owner can remove a room without a receipt at the current revision. */
export const stale =
  test("rejects stale removals and permits a fresh registration", (t) => {
    const owner = t.owner("Owner");
    const visitor = t.writer("Visitor");
    const home = Home({ owner, directory: [{ label: "Home" }] });
    return [
      owner.sends(home.registerSharedSpace, {
        did: "did:key:a",
        title: "Bakery",
        host: "https://example.com",
        kind: "loom",
        receipt: "",
      }),
      owner.presses(control("tab", "Social spaces", home)),
      owner.presses(button("Archive", home)),
      owner.sends(home.removeSharedSpace, { did: "did:key:a", revision: 1 }),
      owner.presses(button("Archived", home)),
      owner.presses(button("Restore", home)),
      visitor.sends(home.removeSharedSpace, { did: "did:key:a", revision: 3 })
        .refused("handler"),
      owner.presses(button("Saved", home)),
      owner.presses(button("Archive", home)),
      owner.sends(home.removeSharedSpace, { did: "did:key:a", revision: 4 }),
      owner.presses(button("Archived", home)),
      owner.lacks(button("Restore", home)),
      owner.sends(home.registerSharedSpace, {
        did: "did:key:a",
        title: "Bakery",
        host: "https://example.com",
        kind: "loom",
        receipt: "",
      }),
      owner.presses(button("Saved", home)),
      owner.presses(button("Archive", home)),
    ];
  });
