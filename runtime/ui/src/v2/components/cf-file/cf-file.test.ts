/**
 * Tests for the address field of CFFile. The file picker and the download
 * need a browser and a server, and T-CLIENT-26 covers them.
 */

// First, so that the document it installs is there when Lit loads.
import { mount } from "../../test-utils/dom.ts";

import { expect } from "@std/expect";
import { describe, it } from "@commonfabric/test-support/test";

import { CFFile } from "./index.ts";

const ADDRESS = "https://pictures.example/loaf.png";

/** Mounts a picker, with the host's callback if `addPicture` is present. */
async function picker(addPicture?: CFFile["addPicture"]) {
  const element = new CFFile();
  element.addPicture = addPicture;
  await mount(element);
  const root = element.shadowRoot!;
  const field = () => root.querySelector<HTMLInputElement>("input[type=url]");
  const submit = () =>
    root.querySelector("form")!.dispatchEvent(
      new Event("submit", { cancelable: true, bubbles: true, composed: true }),
    );
  return { element, field, submit };
}

describe("cf-file", () => {
  it("draws the address field only for a picker whose host adds pictures", async () => {
    const add = () => Promise.resolve(true);
    expect((await picker()).field()).toBeNull();
    const { element, field } = await picker(add);
    expect(field()).not.toBeNull();
    element.downloadUrl = "";
    await element.updateComplete;
    expect(field()).toBeNull();
  });

  it("passes the address to the host and keeps it if the host refuses it", async () => {
    const asked: string[] = [];
    const answers = [false, true];
    const { field, submit } = await picker((address) => {
      asked.push(address);
      return Promise.resolve(answers.shift()!);
    });
    const input = field()!;
    input.value = " " + ADDRESS + " ";
    expect(submit()).toBe(false);
    await Promise.resolve();
    expect(input.value).toContain(ADDRESS);
    submit();
    await Promise.resolve();
    expect(input.value).toBe("");
    submit();
    expect(asked).toEqual([ADDRESS, ADDRESS]);
  });

  it("takes no address from an attribute, a child or a property", async () => {
    const element = new CFFile();
    for (const name of ["address", "value", "add-picture", "addpicture"]) {
      element.setAttribute(name, ADDRESS);
    }
    Object.assign(element, { address: ADDRESS, value: ADDRESS });
    element.innerHTML = '<input type="url" value="' + ADDRESS + '">';
    element.addPicture = () => Promise.resolve(true);
    await mount(element);
    expect(element.shadowRoot!.querySelector("slot")).toBeNull();
    expect(
      element.shadowRoot!.querySelector<HTMLInputElement>("input[type=url]")!
        .value,
    ).toBe("");
  });

  it("tells nothing around it what the person types or pastes", async () => {
    const { element, field, submit } = await picker(() =>
      Promise.resolve(true)
    );
    const heard: string[] = [];
    const types = [
      ..."beforeinput input change keydown keypress keyup paste copy cut drop"
        .split(" "),
      ..."compositionstart compositionupdate compositionend".split(" "),
    ];
    for (const type of [...types, "submit"]) {
      element.addEventListener(type, () => heard.push(type));
    }
    const input = field()!;
    input.value = ADDRESS;
    const init = { bubbles: true, composed: true };
    for (const type of types) input.dispatchEvent(new Event(type, init));
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "a", ...init }));
    submit();
    expect(heard).toEqual([]);
    // A dialog around the picker still closes and keeps the focus inside.
    for (const key of ["Tab", "Escape"]) {
      input.dispatchEvent(new KeyboardEvent("keydown", { key, ...init }));
    }
    expect(heard).toEqual(["keydown", "keydown"]);
  });
});
