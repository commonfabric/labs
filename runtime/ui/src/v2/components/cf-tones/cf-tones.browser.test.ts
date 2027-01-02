import { assertEquals, assertInstanceOf } from "@std/assert";

import { test } from "@commonfabric/test-support/test";

import { registerRowComponents } from "../../row-components.ts";
import { CFTones } from "./cf-tones.ts";
import { provideSoundPreference } from "./preference.ts";

/** Mounts a page with two sounds under a signed listener's preference. */
async function page(listener: string, instance: string) {
  const root = document.createElement("div");
  provideSoundPreference(root, listener, "space", instance);
  const controls = [new CFTones(), new CFTones()];
  for (const control of controls) control.notes = "440";
  root.append(...controls);
  document.body.append(root);
  await Promise.all(controls.map((control) => control.updateComplete));
  return { root, controls };
}

/** Finds the two actions by their order in the control. */
function actions(control: CFTones) {
  const [play, toggle] = control.renderRoot.querySelectorAll("button");
  assertInstanceOf(play, HTMLButtonElement);
  assertInstanceOf(toggle, HTMLButtonElement);
  return { play, toggle };
}

test("a listener mutes this page's tones and can undo it on the next visit", async () => {
  registerRowComponents();
  const id = crypto.randomUUID();
  const first = await page("Ada", id);
  const [one, two] = first.controls;
  try {
    let events = 0;
    first.root.addEventListener("click", () => events++);
    assertEquals(actions(one).play.disabled, false);
    actions(one).toggle.click();
    await Promise.all([one.updateComplete, two.updateComplete]);
    assertEquals(actions(one).play.disabled, true);
    assertEquals(actions(two).play.disabled, true);
    assertEquals(events, 0);
  } finally {
    first.root.remove();
  }
  for (
    const [listener, instance, muted] of [
      ["Sam", id, false],
      ["Ada", id + "-other", false],
      ["Ada", id, true],
      ["Ada", id, false],
    ] as const
  ) {
    const { root, controls: [control] } = await page(listener, instance);
    try {
      assertEquals(actions(control).play.disabled, muted);
      if (muted) {
        actions(control).toggle.click();
        await control.updateComplete;
        assertEquals(actions(control).play.disabled, false);
      }
    } finally {
      root.remove();
    }
  }
});

test("a tone button plays only a bounded list of frequencies", async () => {
  registerRowComponents();
  const control = new CFTones();
  document.body.append(control);
  try {
    for (const notes of ["", "440 oops", "19", "4001", "440 ".repeat(17)]) {
      control.notes = notes;
      await control.updateComplete;
      assertEquals(actions(control).play.disabled, true);
    }
    control.notes = "440";
    await control.updateComplete;
    assertEquals(actions(control).play.disabled, false);
  } finally {
    control.remove();
  }
});
