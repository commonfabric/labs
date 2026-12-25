import { test } from "@commonfabric/pattern-language/test";

import { ProfileFixture as Profile } from "./profile.fixture.tsx";
import { Loom } from "./main.tsx";
import { Named } from "./named.fixture.tsx";
import { Note } from "./note.tsx";

export const existingPanel = test("a writer adds an existing note", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cy = t.reader("Cy");
  const eve = t.stranger("Eve");
  const loom = Loom({});
  const note = Note({ title: "Ideas" });
  return [
    eve.sends(loom.addPanel, { label: "Hidden", piece: note }).refused(
      "not-found",
    ),
    cy.sends(loom.addPanel, { label: "Denied", piece: note }).refused("policy"),
    ben.sends(loom.addPanel, { label: "Ideas", piece: note }),
    ada.sees(loom.panels, [{ label: "Ideas", open: true, mine: false }]),
    ada.sends(loom.addPanel, { label: "Again", piece: note }),
    cy.sees(loom.panels, (rows) => rows[0].piece === rows[1].piece),
  ];
});

export const settings =
  test("owners rename and restyle; nobody else does", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const cy = t.reader("Cy");
    const eve = t.stranger("Eve");
    const loom = Loom({});
    return [
      ada.sees(loom.canAdminister, true),
      ben.sees(loom.canAdminister, false),
      ben.sends(loom.retitle, { title: "Mine" }).refused("policy"),
      cy.sends(loom.restyle, { style: "dark" }).refused("policy"),
      eve.sends(loom.retitle, { title: "Mine" }).refused("not-found"),
      ada.sends(loom.retitle, { title: " " }).refused("handler"),
      ada.sends(loom.retitle, { title: "Garden" }),
      ada.sends(loom.restyle, { style: "dark" }),
      cy.sees(loom.title, "Garden"),
      cy.sees(loom.style, "dark"),
    ];
  });

export const people =
  test("every member, a reader too, writes only their own row", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const cy = t.reader("Cy");
    const eve = t.stranger("Eve");
    const loom = Loom({});
    return [
      cy.sends(loom.join, { displayName: "Cy" }),
      eve.sends(loom.join, { displayName: "Eve" }).refused("not-found"),
      ben.sends(loom.join, { displayName: " " }).refused("handler"),
      ben.sees(loom.people, [{ displayName: "Cy" }]),
      ada.sends(loom.join, { displayName: "Ada" }),
      cy.sends(loom.join, { displayName: "Cy L." }),
      ben.sees(loom.people, [{ displayName: "Ada" }, { displayName: "Cy L." }]),
      ben.sends(
        loom.forget,
        ({ read }) => ({ member: read(loom.peopleRows)[0] }),
      )
        .refused("policy"),
    ];
  });

export const membership =
  test("only an owner records a grant or a revocation", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const loom = Loom({});
    return [
      ben.sends(loom.join, { displayName: "Ben" }),
      ben.sends(loom.granted, ({ read }) => ({
        subject: read(loom.people)[0].principal,
        role: "owner",
      })).refused("policy"),
      ada.sends(loom.granted, ({ read }) => ({
        subject: read(loom.people)[0].principal,
        role: "owner",
      })),
      ben.sends(loom.revoked, ({ read }) => ({
        subject: read(loom.people)[0].principal,
        role: "writer",
      })).refused("policy"),
      ada.sends(loom.revoked, ({ read }) => ({
        subject: read(loom.people)[0].principal,
        role: "writer",
      })),
    ];
  });

export const rosterOrder =
  test("the roster has owners first and then sorts by name", (t) => {
    const cy = t.reader("Cy");
    const eve = t.writer("Eve");
    const ben = t.writer("Ben");
    const abe = t.writer("Abe");
    const ada = t.owner("Ada");
    const loom = Loom({});
    return [
      cy.sends(loom.join, { displayName: "Cy" }),
      ben.sends(loom.join, { displayName: "Ben" }),
      abe.sends(loom.join, { displayName: "Abe" }),
      ada.sends(loom.join, { displayName: "Ada" }),
      // Eve has not joined yet, so the list has no name for this member.
      eve.sees(loom.roster, [
        { role: "owner", name: "Ada" },
        { role: "writer", name: "Abe" },
        { role: "writer", name: "Ben" },
        { role: "writer", name: "", joined: false },
        { role: "reader", name: "Cy" },
      ]),
    ];
  });

export const namedPanel =
  test("a reader sees a panel without a title export", (t) => {
    const ada = t.owner("Ada");
    const cy = t.reader("Cy");
    const loom = Loom({});
    const named = Named({ name: "List" });
    return [
      ada.sends(loom.addPanel, { label: "Tasks", piece: named }),
      cy.sees(loom.panels, [{ label: "Tasks", open: true }]),
      ada.sends(loom.newPanel, { label: "Ideas" }),
      ada.sees(loom.panels, (rows) => rows[0].piece !== rows[1].piece),
    ];
  });

export const joinWithProfile =
  test("join checks profile ownership for both supplied and wished profiles", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const adaProfile = Profile({});
    const loom = Loom({ profile: adaProfile });
    return [
      ada.sends(adaProfile.rename, { displayName: "Ada Lovelace" }),
      // Join without displayName takes the name from a profile naming the sender.
      ada.sends(loom.join, { profile: adaProfile }),
      ben.sees(loom.people, [{ displayName: "Ada Lovelace" }]),
      // Explicitly supplying someone else's profile is refused.
      ben.sends(loom.join, { profile: adaProfile }).refused("handler"),
      // When state.profile names someone else, join uses the supplied name without linking the profile.
      ben.sends(loom.join, { displayName: "Ben" }),
      ada.sees(
        loom.people,
        (rows) =>
          rows.some((r) => r.displayName === "Ben") &&
          rows.some((r) => r.displayName === "Ada Lovelace"),
      ),
      ada.sees(
        loom.peopleRows,
        (rows) =>
          rows.some((r) =>
            r.displayName === "Ben" && r.profile === undefined
          ) &&
          rows.some((r) =>
            r.displayName === "Ada Lovelace" && r.profile !== undefined
          ),
      ),
    ];
  });
