/** Checks which controls a waiting event marks, and for how long. */

import { expect } from "@std/expect";
import { describe, it } from "@commonfabric/test-support/test";

import { UploadedFile } from "../../src/protocol/blob.ts";
import type { Change, RenderEvent } from "../../src/render/change.ts";
import type { TemplateNode } from "../../src/render/ir.ts";
import {
  binding,
  element,
  fixture,
  key,
  mount,
  setHole,
  template,
} from "../fixtures.ts";

const uploaded = new UploadedFile("notes.txt", {
  kind: "blob",
  hash: "11".repeat(32),
  space: "22".repeat(32),
  mediaType: "text/plain",
  size: 1n,
}, new Uint8Array());

/** Mounts `node` and starts a sign for each gesture it reports. */
function page(
  node: TemplateNode,
  sinks: Parameters<typeof template>[1] = [],
  changes: Change[] = [],
) {
  const gestures: RenderEvent[] = [];
  const timers = new Set<() => void>();
  const { document, root, renderer } = fixture({
    files: {
      upload: () => Promise.resolve(uploaded),
      read: () => Promise.reject(new Error("Unexpected read")),
    },
    onEvent(gesture: RenderEvent) {
      const signs = renderer.pendingSigns;
      signs.start(gesture, (callback) => {
        timers.add(callback);
        return () => timers.delete(callback);
      });
      signs.sent(gesture, `${gestures.push(gesture)}`);
    },
  });
  renderer.registerTemplate(
    key(1),
    template(node, sinks),
    new Map([[0, "checkbox"], [1, "false"]]),
  );
  expect(renderer.apply([mount(1, 1), ...changes])).toEqual([]);
  return {
    root,
    document,
    renderer,
    signs: renderer.pendingSigns,
    timers,
    gestures,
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

  for (const reduced of [false, true]) {
    it(`${reduced ? "fades" : "pulses"} below the control's own opacity`, () => {
      const { control, document, signs, wait } = page(press("li"));
      Object.assign(document, {
        defaultView: {
          matchMedia: () => ({ matches: reduced }),
          getComputedStyle: () => ({ opacity: "0.5" }),
        },
      });
      const row = control("li");
      const running: [PropertyIndexedKeyframes, KeyframeAnimationOptions][] =
        [];
      Object.assign(row, {
        animate(...animation: typeof running[number]) {
          running.push(animation);
          return { cancel: () => running.pop() };
        },
      });
      row.dispatch(new Event("click"));
      expect(running).toEqual([]);
      wait();
      const [[{ opacity }, { iterations }]] = running;
      expect(opacity).toEqual(reduced ? 0.35 : [0.45, 0.35]);
      expect(iterations).toBe(reduced ? undefined : Infinity);
      signs.finish("1");
      expect(running).toEqual([]);
    });
  }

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

  it("marks a component that is clicked and not a set of tabs", () => {
    const { control, wait } = page(element("div", [
      press("cf-chip", "cf-remove"),
      press("cf-tabs", "cf-change"),
    ]));
    control("cf-chip").dispatch(new Event("cf-remove"));
    control("cf-tabs").dispatch(new Event("cf-change"));
    wait();
    expect(control("cf-chip").getAttribute("aria-busy")).toBe("true");
    expect(control("cf-tabs").getAttribute("aria-busy")).toBe(null);
  });

  it("marks a file picker after the upload", async () => {
    const { control, timers, wait } = page(element("cf-file", [], [], [[
      "cf-files",
      {
        ...binding(),
        arguments: new Map([[0, { kind: "Payload", name: "files" }]]),
      },
    ]]));
    const files = [new File(["a"], "notes.txt")];
    control("cf-file").dispatch(
      new CustomEvent("cf-files", { detail: { files } }),
    );
    expect(timers.size).toBe(0);
    await new Promise<void>((resolve) => setTimeout(resolve));
    wait();
    expect(control("cf-file").getAttribute("aria-busy")).toBe("true");
  });

  it("marks a reviewed control that submits itself", () => {
    const { control, document, wait } = page(
      element("cf-submit-input", [], [
        ["data-ui-action", { kind: "Constant", value: 1 }],
      ], [["submit", binding()]]),
    );
    const input = control("cf-submit-input");
    document.activeElement = input;
    input.dispatch(new Event("submit"));
    wait();
    expect(input.getAttribute("aria-busy")).toBe("true");
  });

  describe("in a form", () => {
    const form = (
      ...attributes: (readonly [string, { kind: "Constant"; value: number }])[]
    ) =>
      page(element(
        "form",
        [element("input"), element("button", [], attributes)],
        [],
        [["submit", binding()]],
      ));
    const submitBy = ({ control }: ReturnType<typeof page>) =>
      control("form").dispatch(
        Object.assign(new Event("submit"), { submitter: control("button") }),
      );

    it("marks the button that submits", () => {
      const f = form();
      submitBy(f);
      f.wait();
      expect(f.control("button").getAttribute("aria-busy")).toBe("true");
      expect(f.control("form").getAttribute("aria-busy")).toBe(null);
    });

    it("marks the field that submits", () => {
      const f = form();
      f.document.activeElement = f.control("input");
      f.control("form").dispatch(new Event("submit"));
      f.wait();
      expect(f.control("input").getAttribute("aria-busy")).toBe("true");
      expect(f.control("form").getAttribute("aria-busy")).toBe(null);
    });

    it("leaves a button whose template sets its own state", () => {
      const f = form(["aria-busy", { kind: "Constant", value: 1 }]);
      submitBy(f);
      expect(f.timers.size).toBe(0);
      expect(f.control("button").getAttribute("aria-busy")).toBe("false");
    });

    it("leaves a reviewed button to its own event", () => {
      const f = form(["data-ui-action", { kind: "Constant", value: 1 }]);
      submitBy(f);
      expect(f.timers.size).toBe(0);
    });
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
    const { control, renderer, wait } = page(press("button"));
    const button = control("button");
    button.dispatch(new Event("click"));
    renderer.apply([{ kind: "Unmount", instance: 1 }]);
    wait();
    expect(button.getAttribute("aria-busy")).toBe(null);
  });

  it("marks a control while the page does not show its pending text", () => {
    const button = (hole: number) =>
      element("button", [], [
        ["data-pending-group", { kind: "Constant", value: 0 }],
        ["data-pending-text", { kind: "Hole", hole }],
      ], [["click", binding()]]);
    const output = element("span", [], [
      ["data-pending-output", { kind: "Constant", value: 0 }],
    ]);
    const change = (hole: number, value?: string) =>
      renderer.apply([setHole(1, hole, value)]);
    const { gestures, renderer, root, wait } = page(
      element("div", [button(0), button(1), output]),
      [{ kind: "Attribute" }, { kind: "Attribute" }],
      [setHole(1, 0, "Yes"), setHole(1, 1, "No")],
    );
    const displays = renderer.pendingDisplays;
    const [first, second] = root.descendants("button");
    const [text] = root.descendants("span");
    const shown = () => [
      text.textContent,
      first.getAttribute("aria-busy"),
      second.getAttribute("aria-busy"),
    ];
    first.dispatch(new Event("click"));
    displays.start(gestures[0], "1");
    wait();
    expect(shown()).toEqual(["Yes", null, null]);
    // A change of another control leaves the text in place.
    change(1, "Maybe");
    expect(shown()).toEqual(["Yes", null, null]);

    // Two presses of one group hide both texts.
    second.dispatch(new Event("click"));
    displays.start(gestures[1], "2");
    expect(shown()).toEqual(["", "true", null]);
    wait();
    expect(shown()).toEqual(["", "true", "true"]);
    renderer.pendingSigns.clear((id) => id !== "1");
    displays.clear((id) => id === "1");
    expect(shown()).toEqual(["", null, "true"]);
    renderer.pendingSigns.finish("2");
    displays.clear();
    expect(shown()).toEqual(["", null, null]);

    // An update can also take the text away.
    first.dispatch(new Event("click"));
    displays.start(gestures[2], "3");
    wait();
    expect(shown()).toEqual(["Yes", null, null]);
    change(0);
    expect(shown()).toEqual(["", "true", null]);
  });

  it("stops waiting when the page closes", () => {
    const { control, renderer, timers } = page(press("button"));
    control("button").dispatch(new Event("click"));
    expect(timers.size).toBe(1);
    renderer.dispose();
    expect(timers.size).toBe(0);
  });

  it("forgets the presses of a page that another replaces", () => {
    const { control, renderer, signs, timers } = page(press("button"));
    control("button").dispatch(new Event("click"));
    expect(timers.size).toBe(1);
    renderer.clear();
    expect(timers.size).toBe(0);
    signs.finish("1");
  });
});
