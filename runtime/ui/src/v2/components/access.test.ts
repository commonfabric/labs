import { settle } from "../test-utils/dom.ts";

import { expect } from "@std/expect";
import { didFromDigest } from "@commonfabric/identity/peer";
import { afterEach, describe, it } from "@commonfabric/test-support/test";

import { registerRowControls } from "../../../../client/src/bindings/controls.ts";
import { providePeople } from "../../../../client/src/bindings/people.ts";
import { accessActs } from "../../../../client/src/render/access.ts";
import {
  readSpaceArguments,
  spaceVerbs,
} from "../../../../client/src/protocol/space.ts";
import { describeControl } from "../../../../client/src/render/described.ts";

import { type AccessFace, drawAccess } from "./access.ts";

const space = didFromDigest(new Uint8Array(32).fill(1));
const subject = didFromDigest(new Uint8Array(32).fill(2));
const person = {
  initial: "B",
  name: "Ben",
  ring: "blue",
  unfamiliar: false,
};
const invite = {
  accessAct: "invite",
  accessSubject: subject,
  accessRole: "writer",
};
const link = {
  accessAct: "link",
  accessLimit: 1,
  accessUntil: Date.UTC(2040, 4, 3),
  accessRole: "reader",
};

/** The fields and names supplied by the renderer and its host. */
function display(
  fields: Record<string, unknown>,
  face: AccessFace | undefined,
  space = "Family",
) {
  return drawAccess(
    new Map(Object.entries({ accessSpace: "room", ...fields })),
    space,
    face,
  );
}

describe("drawAccess()", () => {
  it("names the viewer’s person, the role and the existing contents", () => {
    const body = display(invite, person);
    expect(body.hasAttribute("data-shown")).toBe(true);
    expect(body.querySelector("i")?.textContent).toBe("B");
    expect(body.querySelector("b")?.style.background).toContain("blue");
    expect(body.textContent).toContain(
      "Ben · can read and change · Family and everything already in it",
    );
    const give = display(
      { ...invite, accessAct: "give", accessRole: "owner" },
      { ...person, unfamiliar: true },
    );
    expect(give.textContent).toContain("Give access to");
    expect(give.textContent).toContain(
      "Ben · Not known to you · " + subject.slice(-6),
    );
    expect(give.textContent).toContain("can do everything, also remove you");
  });

  it("distinguishes removing an unfamiliar person from deleting the space", () => {
    const take = display({ accessAct: "take", accessSubject: subject }, {
      name: "",
      ring: "",
      initial: "",
      unfamiliar: false,
    });
    expect(take.textContent).toBe(
      "Remove ?Not known to you · " + subject.slice(-6) + " from Family",
    );
    expect(take.textContent).not.toContain(subject);
    for (const members of [1, 5]) {
      const body = display(
        { accessAct: "delete", accessMembers: members },
        undefined,
      );
      expect(body.textContent).toBe(
        "Delete Family, for all " + (members === 1 ? "1 member" : "5 members"),
      );
    }
  });

  it("shows both limits of a link and the ability that it grants", () => {
    const owner = display({ ...link, accessRole: "owner" }, undefined);
    expect(owner.textContent).toContain("can do everything, also remove you");
    for (const limit of [1, 20]) {
      const body = display({ ...link, accessLimit: limit }, undefined);
      expect(body.textContent).toContain(
        limit === 1 ? "up to 1 person, until" : "up to 20 people, until",
      );
      expect(body.textContent).toContain("2040");
      expect(body.textContent).toContain(
        "can read · Family and everything already in it",
      );
    }
  });

  it("leaves the change unavailable without a complete, unambiguous description", () => {
    for (
      const body of [
        display(invite, person, " "),
        display(invite, undefined),
        display({ ...invite, accessRole: "guest" }, person),
        display({ ...invite, accessSubject: "Ben" }, person),
        display({ ...invite, accessLimit: 1 }, person),
        display({ ...link, accessLimit: 1.5 }, undefined),
        display({ ...link, accessUntil: Number.MAX_SAFE_INTEGER }, undefined),
        display({ accessAct: "delete", accessMembers: 0 }, undefined),
      ]
    ) {
      expect(body.hasAttribute("data-shown")).toBe(false);
      expect(body.textContent).toBe("Membership change unavailable");
    }
  });
});

registerRowControls();

/** A display whose host has yet to supply names. */
function invitation() {
  return Object.assign(document.createElement("cf-access"), {
    accessAct: "invite",
    accessSpace: space,
    accessSubject: subject,
    accessRole: "writer",
  });
}

describe("cf-access", () => {
  afterEach(() => document.body.replaceChildren());

  it("binds the shown roles, people and local space in display order", async () => {
    const control = document.createElement("button");
    document.body.append(control);
    providePeople(control, {
      resolve() {
        return Promise.resolve([{ state: "unknown" }]);
      },
      space: (did) => Promise.resolve(did === space ? "Family" : undefined),
    });
    const give = Object.assign(invitation(), {
      accessAct: "give",
      accessSpace: "here",
      accessHere: "01".repeat(32),
    });
    const take = Object.assign(document.createElement("cf-access"), {
      accessAct: "take",
      accessSpace: space,
      accessSubject: "everyone",
    });
    const remove = Object.assign(document.createElement("cf-access"), {
      accessAct: "delete",
      accessSpace: space,
      accessMembers: 3,
    });
    control.append(give, take, remove);
    expect(accessActs(control)).toEqual([]);
    await settle();
    const acts = accessActs(control);
    expect(accessActs(control, new Set([take]))).toEqual([acts[1]]);
    expect(acts.map((act) => act.verb)).toEqual([
      spaceVerbs.grant,
      spaceVerbs.revoke,
      spaceVerbs.delete,
    ]);
    for (const act of acts) expect(act.space.toHex()).toBe("01".repeat(32));
    const grant = readSpaceArguments(acts[0].terms);
    expect(grant.get(1)).toEqual({
      kind: "bytes",
      value: new Uint8Array(32).fill(2),
    });
    expect(grant.get(2)).toEqual({ kind: "enum", value: 2 });
    expect(readSpaceArguments(acts[1].terms).get(1)).toEqual({
      kind: "bytes",
      value: new Uint8Array(),
    });
    expect(readSpaceArguments(acts[2].terms).get(1)).toEqual({
      kind: "bytes",
      value: acts[2].space,
    });
    Object.assign(give, { accessRole: "owner" });
    expect(readSpaceArguments(accessActs(control)[0].terms).get(2)).toEqual({
      kind: "enum",
      value: 3,
    });
    Object.assign(give, { accessSubject: "not a person" });
    expect(accessActs(control).length).toBe(2);
    Object.assign(give, { accessSubject: undefined });
    expect(accessActs(control).length).toBe(2);
  });

  it("shares a host lookup with a face and replaces the display on a rename", async () => {
    const root = document.createElement("div");
    document.body.append(root);
    let name = "Ben";
    let refresh: (() => void) | undefined;
    let reads = 0;
    providePeople(root, {
      subscribe(_, changed) {
        refresh = changed;
        return () => {
          refresh = undefined;
        };
      },
      resolve(references) {
        reads++;
        expect(references).toEqual([{ principal: subject }]);
        return Promise.resolve([{
          state: "proved",
          principal: subject,
          name: "Benjamin",
          yourName: name,
          inPeople: true,
        }]);
      },
      space: () => Promise.resolve("Family"),
    });
    const act = invitation();
    const face = Object.assign(document.createElement("cf-profile-badge"), {
      person: { principal: subject },
      profile: { name: "Mallory" },
    });
    root.append(act, face);
    const display = () => act.shadowRoot!.querySelector("article[data-shown]");
    expect(display()).toBeNull();
    await settle();
    const first = display();
    expect(first?.textContent).toContain("Ben · can read and change · Family");
    expect(face.shadowRoot!.querySelector(".name")?.textContent).toBe(
      "Benjamin",
    );
    expect(reads).toBe(1);
    refresh!();
    await settle();
    expect(display()).toBe(first);
    name = "Benny";
    refresh!();
    await settle();
    expect(first?.isConnected).toBe(false);
    expect(display()?.textContent).toContain("Benny");
    face.remove();
    Object.assign(act, {
      accessAct: "link",
      accessRole: "owner",
      accessSubject: undefined,
      accessLimit: 1,
      accessUntil: Date.UTC(2040, 0, 1),
    });
    await settle();
    expect(display()?.textContent).toContain("up to 1 person");
    Object.assign(act, {
      accessAct: "delete",
      accessLimit: false,
      accessUntil: false,
      accessRole: undefined,
      accessMembers: 2,
    });
    expect(display()?.textContent).toBe("Delete Family, for all 2 members");
    act.remove();
    await settle();
    expect(refresh).toBeUndefined();
  });

  it("stays unavailable without a host or a space title", async () => {
    const act = invitation();
    document.body.append(act);
    expect(act.shadowRoot!.querySelector("article")?.textContent).toBe(
      "Membership change unavailable",
    );
    const root = document.createElement("div");
    providePeople(root, {
      resolve: () => Promise.resolve([{ state: "unknown" }]),
      space: () => Promise.reject(new Error("offline")),
    });
    document.body.append(root);
    root.append(act);
    await settle();
    expect(act.shadowRoot!.querySelector("article[data-shown]")).toBeNull();
  });

  it("keeps an authored description when an act and a separate value go away", () => {
    const button = document.createElement("button");
    const act = invitation();
    const amount = document.createTextNode("20");
    button.append(act, amount);
    button.setAttribute("aria-describedby", "help");
    button.setAttribute("aria-label", "Approve");
    const values = [{ text: subject, nodes: [act] }, {
      text: space,
      nodes: [act],
    }, { text: "20", nodes: [amount] }];
    const describe = describeControl(button, () => values);
    describe();
    const ids = button.getAttribute("aria-describedby")!.split(" ");
    expect(ids).toEqual(["help", act.id, button.querySelector("span")!.id]);
    expect(button.querySelector("span")!.textContent).toBe("20");
    values.length = 0;
    describe();
    expect(button.getAttribute("aria-describedby")).toBe("help");
    expect(button.querySelector("span")).toBeNull();
    expect(act.hasAttribute("id")).toBe(false);
  });
});
