/** Checks which controls a waiting event marks, and for how long. */

import { expect } from "@std/expect";
import { describe, it } from "@commonfabric/test-support/test";

import type { RenderEvent } from "../../src/render/change.ts";
import type { TemplateNode } from "../../src/render/ir.ts";
import {
  binding,
  element,
  fixture,
  key,
  mount,
  template,
} from "../fixtures.ts";

/** Mounts `node` and starts a sign for each gesture it reports. */
function page(node: TemplateNode) {
  let presses = 0;
  const timers = new Set<() => void>();
  const { root, renderer } = fixture({
    onEvent: (gesture: RenderEvent) =>
      renderer.pendingSigns.start(gesture, `${++presses}`, (callback) => {
        timers.add(callback);
        return () => timers.delete(callback);
      }),
  });
  renderer.registerTemplate(
    key(1),
    template(node),
    new Map([[0, "checkbox"], [1, "false"]]),
  );
  expect(renderer.apply([mount(1, 1)])).toEqual([]);
  return {
    renderer,
    signs: renderer.pendingSigns,
    timers,
    control: (tag: string) => root.descendants(tag)[0]!,
    wait() {
      for (const timer of [...timers]) if (timers.delete(timer)) timer();
    },
  };
}

const press = (tag: string, type = "click") =>
  element(tag, [], [], [[type, binding()]]);

describe("signs", () => {
  it("keeps the mark until every press of the control is answered", () => {
    const { control, signs, wait } = page(press("button"));
    const button = control("button");
    button.dispatch(new Event("click"));
    wait();
    button.dispatch(new Event("click"));
    wait();
    signs.finish("1");
    expect(button.getAttribute("aria-busy")).toBe("true");
    signs.finish("2");
    expect(button.getAttribute("aria-busy")).toBe(null);
  });

  it("fades the control and restores it", () => {
    const { control, signs, wait } = page(press("li"));
    const row = control("li");
    let faded = 0;
    Object.assign(row, {
      animate() {
        faded++;
        return { cancel: () => faded-- };
      },
    });
    row.dispatch(new Event("click"));
    expect(faded).toBe(0);
    wait();
    expect(faded).toBe(1);
    signs.finish("1");
    expect(faded).toBe(0);
  });

  it("marks a changed checkbox and no changed text", () => {
    const { control, wait } = page(element("div", [
      element("input", [], [["type", { kind: "Constant", value: 0 }]], [[
        "change",
        binding(),
      ]]),
      press("textarea", "change"),
    ]));
    for (const tag of ["input", "textarea"]) {
      control(tag).dispatch(new Event("change"));
    }
    wait();
    expect(control("input").getAttribute("aria-busy")).toBe("true");
    expect(control("textarea").getAttribute("aria-busy")).toBe(null);
  });

  it("does not mark a control for typing or keys", () => {
    const { control, timers } = page(element("div", [
      press("input", "input"),
      press("section", "keydown"),
    ]));
    control("input").dispatch(new Event("input"));
    control("section").dispatch(new Event("keydown"));
    expect(timers.size).toBe(0);
  });

  it("marks the button that submits a form", () => {
    const { control, wait } = page(
      element("form", [element("button")], [], [["submit", binding()]]),
    );
    const event = Object.assign(new Event("submit"), {
      submitter: control("button"),
    });
    control("form").dispatch(event);
    wait();
    expect(control("button").getAttribute("aria-busy")).toBe("true");
    expect(control("form").getAttribute("aria-busy")).toBe(null);
  });

  it("leaves a control whose template sets its own state", () => {
    const { control, timers } = page(
      element("button", [], [["aria-busy", { kind: "Constant", value: 1 }]], [
        ["click", binding()],
      ]),
    );
    control("button").dispatch(new Event("click"));
    expect(timers.size).toBe(0);
    expect(control("button").getAttribute("aria-busy")).toBe("false");
  });

  it("does not mark a control that left the page", () => {
    const { control, renderer, timers, wait } = page(press("button"));
    const button = control("button");
    button.dispatch(new Event("click"));
    renderer.apply([{ kind: "Unmount", instance: 1 }]);
    wait();
    expect(button.getAttribute("aria-busy")).toBe(null);
    renderer.dispose();
    expect(timers.size).toBe(0);
  });
});
