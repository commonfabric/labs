import { control, mockFile, test } from "@commonfabric/pattern-language/test";

import { ProfileFixture as Profile } from "./profile.fixture.tsx";
import { FabriChat } from "./main.tsx";

export const moderation =
  test("only an owner can record a grant or a revocation", (t) => {
    const ada = t.owner("Ada");
    const bea = t.writer("Bea");
    const room = FabriChat({
      attachments: [],
      members: [{ room: "studio", actor: bea, name: "Bea" }],
    });
    return [
      ada.sees(room.role, "owner"),
      bea.sees(room.role, "writer"),
      bea.sends(
        room.granted,
        ({ read }) => ({
          role: "writer",
          subject: read(room.participants)[0].actor,
        }),
      ).refused("policy"),
      ada.sends(
        room.granted,
        ({ read }) => ({
          role: "writer",
          subject: read(room.participants)[0].actor,
        }),
      ),
      ada.sees(room.invitations, 1),
      bea.sends(
        room.revoked,
        ({ read }) => ({
          role: "writer",
          subject: read(room.participants)[0].actor,
        }),
      ).refused("policy"),
      ada.sends(
        room.revoked,
        ({ read }) => ({
          role: "writer",
          subject: read(room.participants)[0].actor,
        }),
      ),
      ada.sees(room.invitations, 0),
      bea.sends(room.obliterate, { confirm: true }).refused("policy"),
    ];
  });

export const upload =
  test("the file picker stages a room reference for its author alone", (t) => {
    const ada = t.owner("Ada");
    const bea = t.writer("Bea");
    const room = FabriChat({ attachments: [] });
    return [
      ada.sends(room.attach, {
        files: [{ name: "hello.txt", file: mockFile("text/plain", "Hello") }],
      }),
      ada.sees(room.uploads, [{
        name: "hello.txt",
        file: mockFile("text/plain", "Hello"),
      }]),
      bea.sees(room.uploads, []),
    ];
  });

export const review =
  test("an owner cannot change the title without a reviewed gesture", (t) => {
    const ada = t.owner("Ada");
    const room = FabriChat({ attachments: [] });
    return [
      ada.sends(room.retitle, { detail: { value: "Hidden" } }).refused(
        "policy",
      ),
      ada.sees(room.title, "Design studio"),
    ];
  });

/** The name at creation needs no press. Only a confirmed rename replaces it. */
export const naming =
  test("a room shows its first name until an owner renames it", (t) => {
    const ada = t.owner("Ada");
    const bea = t.writer("Bea");
    const room = FabriChat({ attachments: [], firstTitle: "Street gardens" });
    return [
      bea.sees(room.title, "Street gardens"),
      bea.sees(control("h2", "", room).all.textContent, [
        " FabriChat",
        "Street gardens",
      ]),
      ada.reviews(
        room.retitle,
        { detail: { value: "Herb gardens" } },
        "RenameRoom",
        "FabriChat",
        ["FabriChat"],
      ),
      bea.sees(room.title, "Herb gardens"),
      bea.sees(control("h2", "", room).all.textContent, [
        " FabriChat",
        "Herb gardens",
      ]),
    ];
  });

/** LABEL-104 requires the attestation to match the viewer's own principal. */
export const profile =
  test("a profile attested for one owner never names another viewer", (t) => {
    const ada = t.owner("Ada");
    const bea = t.writer("Bea");
    const adaProfile = Profile({});
    const room = FabriChat({
      attachments: [],
      profile: adaProfile,
    });
    return [
      ada.sends(adaProfile.rename, { displayName: "Ada" }),
      ada.sees(room.profileName, "Ada"),
      bea.sees(room.profileName, ""),
    ];
  });
