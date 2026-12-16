import { button, mockFile, test } from "@commonfabric/pattern-language/test";

import { Profile } from "./main.tsx";

export const naming =
  test("only an owner names the profile, and it names that owner", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const cy = t.reader("Cy");
    const eve = t.stranger("Eve");
    const card = Profile({});
    return [
      cy.sees(card.profile, undefined),
      ben.sends(card.rename, { displayName: "Ada" }).refused("policy"),
      cy.sends(card.rename, { displayName: "Ada" }).refused("policy"),
      eve.sends(card.rename, { displayName: "Ada" }).refused("not-found"),
      ada.sends(card.rename, { displayName: "  " }).refused("handler"),
      ada.sends(card.rename, { displayName: "Ada L." }),
      cy.sees(card.profile, { displayName: "Ada L." }),
      ada.sees(card.mine, true),
      cy.sees(card.mine, false),
      ben.lacks(button("Save name", card)),
      cy.lacks(button("Save name", card)),
    ];
  });

export const picture =
  test("the picture is an image the owner stored in this space", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const card = Profile({});
    return [
      ada.sends(card.setPicture, {
        files: [{ name: "a.png", file: mockFile("image/png", "png") }],
      }).refused("handler"),
      ada.sends(card.rename, { displayName: "Ada" }),
      ada.sends(card.setPicture, {
        files: [{ name: "a.txt", file: mockFile("text/plain", "text") }],
      }).refused("handler"),
      ben.sends(card.setPicture, {
        files: [{ name: "b.png", file: mockFile("image/png", "png") }],
      }).refused("policy"),
      ada.sends(card.setPicture, {
        files: [{ name: "a.png", file: mockFile("image/png", "png") }],
      }),
      ben.sees(card.profile, (p) => p !== undefined && p.picture !== undefined),
      ada.sends(card.rename, { displayName: "Ada L." }),
      ben.sees(card.profile, (p) => p !== undefined && p.picture !== undefined),
      ada.sends(card.clearPicture, undefined),
      ben.sees(card.profile, (p) => p !== undefined && p.picture === undefined),
    ];
  });
