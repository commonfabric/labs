import { didFromDigest } from "@commonfabric/identity/peer";
import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { componentBindings, type RenderEvent } from "../mod.ts";
import {
  binding,
  element,
  fixture,
  key,
  mount,
  template,
} from "../../test/fixtures.ts";

describe("template properties", () => {
  for (
    const [tag, name] of [
      ["cf-button", "variant"],
      ["cf-checkbox", "checked"],
      ["cf-input", "placeholder"],
      ["cf-select", "items"],
      ["cf-tabs", "$value"],
      ["cf-textarea", "rows"],
      ["cf-copy-button", "text"],
      ["cf-code-editor", "highlights"],
      ["cf-badge", "color"],
      ["cf-message-input", "buttonText"],
      ["cf-image-input", "maxImages"],
      ...["flex", "showScrollbar", "fadeEdges", "snapToBottom"].map((n) => [
        "cf-vscroll",
        n,
      ]),
      ["cf-vstack", "gap"],
      ...["variant", "tone", "block", "truncate"].map((n) => ["cf-text", n]),
      ["cf-heading", "level"],
      ["cf-heading", "noMargin"],
      ["cf-separator", "orientation"],
      ["cf-separator", "decorative"],
      ...["value", "max", "indeterminate"].map((n) => ["cf-progress", n]),
      ["cf-hover-reveal", "revealed"],
      ["cf-tones", "notes"],
      ...["label", "color", "size", "removable", "interactive"].map((n) => [
        "cf-chip",
        n,
      ]),
      ...["label", "description", "expandable", "expanded", "disabled"].map((
        n,
      ) => ["cf-list-item", n]),
      ...[
        "name",
        "code",
        "ctrl",
        "meta",
        "alt",
        "shift",
        "ignoreEditable",
        "preventDefault",
        "stopPropagation",
        "allowRepeat",
      ].map((n) => ["cf-keybind", n]),
      ["cf-collapsible", "open"],
      ["cf-collapsible", "disabled"],
      ["cf-resizable-panel-group", "direction"],
      ["cf-resizable-panel-group", "stackBelow"],
      ...["minSize", "defaultSize", "maxSize", "collapsible", "hideWhenStacked"]
        .map((n) => ["cf-resizable-panel", n]),
      ["cf-resizable-handle", "withHandle"],
    ]
  ) {
    it(`accepts the declared ${name} property on ${tag}`, () => {
      const { renderer, root } = fixture();
      renderer.registerTemplate(
        key(1),
        template({
          kind: "Component",
          component: tag,
          children: [],
          events: new Map(),
          properties: new Map([[name, { kind: "Constant", value: 0 }]]),
        }),
        new Map([[0, "example"]]),
      );
      expect(renderer.apply([mount(1, 1)])).toEqual([]);
      expect(
        Reflect.get(root.elements(tag)[0], name === "$value" ? "value" : name),
      ).toBe("example");
    });
  }

  // Each is a property the element has, or once had, that the component table
  // does not declare: the heading's theme, the chip's retired variant, the
  // text's hidden flag, the list item's own slot state, the keybind's key
  // (which JSX keeps for list identity) and the group's measured width.
  for (
    const [tag, name] of [
      ["cf-heading", "theme"],
      ["cf-progress", "min"],
      ["cf-hover-reveal", "open"],
      ["cf-tones", "muted"],
      ["cf-chip", "variant"],
      ["cf-text", "hidden"],
      ["cf-list-item", "_hasDetail"],
      ["cf-keybind", "key"],
      ["cf-resizable-panel-group", "_width"],
    ]
  ) {
    it(`refuses the undeclared ${name} property on ${tag}`, () => {
      const { renderer, root } = fixture();
      renderer.registerTemplate(
        key(1),
        template({
          kind: "Component",
          component: tag,
          children: [],
          events: new Map(),
          properties: new Map([[name, { kind: "Constant", value: 0 }]]),
        }),
        new Map([[0, "example"]]),
      );
      expect(renderer.apply([mount(1, 1)])).toEqual([
        { kind: "sink-violation", changeIndex: 0, templateKey: key(1) },
      ]);
      expect(Reflect.get(root.elements(tag)[0], name)).not.toBe("example");
    });
  }

  for (const tag of ["button", "cf-button", "cf-submit-input"]) {
    it(`mounts the action as a DOM attribute on ${tag}`, () => {
      const { renderer, root } = fixture();
      const action = { kind: "Constant", value: 0 } as const;
      renderer.registerTemplate(
        key(1),
        template(
          tag === "button" ? element(tag, [], [["data-ui-action", action]]) : {
            kind: "Component",
            component: tag,
            properties: new Map([["data-ui-action", action]]),
            children: [],
            events: new Map(),
          },
        ),
        new Map([[0, "CreateProfile"]]),
      );
      expect(renderer.apply([mount(1, 1)])).toEqual([]);
      expect(root.elements(tag)[0].getAttribute("data-ui-action")).toBe(
        "CreateProfile",
      );
    });
  }
});

describe("T-CLIENT-25", () => {
  it("passes only canonical principal input to the event binding", () => {
    const events: RenderEvent[] = [];
    const { root, renderer } = fixture({
      components: componentBindings,
      onEvent: (e) => events.push(e),
    });
    renderer.registerTemplate(
      key(1),
      template({
        kind: "Component",
        component: "cf-principal-input",
        children: [],
        properties: new Map(),
        events: new Map([["cf-change", {
          ...binding(),
          arguments: new Map([[0, { kind: "Payload", name: "value" }]]),
        }]]),
      }),
    );
    expect(renderer.apply([mount(1, 1)])).toEqual([]);
    const [input] = root.elements("cf-principal-input");
    const did = didFromDigest(new Uint8Array(32));
    for (const value of ["", "not a DID", did + " ", did]) {
      input.dispatch(new CustomEvent("cf-change", { detail: { value } }));
    }
    expect(events.map((e) => e.payload)).toEqual([{ value: did }]);
  });

  it("passes a finder's pick only when it is one reference, whatever the handler takes of it", () => {
    const did = didFromDigest(new Uint8Array(32));
    for (const takes of [true, false]) {
      const events: RenderEvent[] = [];
      const { root, renderer } = fixture({
        components: componentBindings,
        onEvent: (e) => events.push(e),
      });
      const pick = (name: string) => ({
        ...binding(),
        arguments: new Map(
          takes ? [[0, { kind: "Payload", name } as const]] : [],
        ),
      });
      renderer.registerTemplate(
        key(1),
        template({
          kind: "Component",
          component: "cf-person-input",
          children: [],
          properties: new Map(),
          events: new Map([
            ["cf-pick-principal", pick("value")],
            ["cf-pick-address", pick("address")],
          ]),
        }),
      );
      expect(renderer.apply([mount(1, 1)])).toEqual([]);
      const [finder] = root.elements("cf-person-input");
      for (const value of ["", "not a DID", did + " ", 7, did]) {
        finder.dispatch(
          new CustomEvent("cf-pick-principal", { detail: { value } }),
        );
      }
      for (const address of ["", 7, undefined, "ada@example.com"]) {
        finder.dispatch(
          new CustomEvent("cf-pick-address", { detail: { address } }),
        );
      }
      // A pick with nothing in it, or the other kind's field, is no pick.
      finder.dispatch(new CustomEvent("cf-pick-address", { detail: {} }));
      finder.dispatch(
        new CustomEvent("cf-pick-address", { detail: { value: did } }),
      );
      finder.dispatch(
        new CustomEvent("cf-pick-principal", {
          detail: { address: "ada@example.com" },
        }),
      );
      expect(events.map((e) => [e.eventType, e.payload])).toEqual(
        takes
          ? [
            ["cf-pick-principal", { value: did }],
            ["cf-pick-address", { address: "ada@example.com" }],
          ]
          : [["cf-pick-principal", undefined], ["cf-pick-address", undefined]],
      );
    }
  });

  it("delivers only the declared cf-scroll measurements for cf-vscroll", () => {
    const events: RenderEvent[] = [];
    const { root, renderer } = fixture({
      components: componentBindings,
      onEvent: (e) => events.push(e),
    });
    renderer.registerTemplate(
      key(1),
      template({
        kind: "Component",
        component: "cf-vscroll",
        children: [],
        properties: new Map(),
        events: new Map([["cf-scroll", {
          ...binding(),
          arguments: new Map([
            [0, { kind: "Payload", name: "scrollTop" }],
            [1, { kind: "Payload", name: "scrollHeight" }],
            [2, { kind: "Payload", name: "clientHeight" }],
            [3, { kind: "Payload", name: "scrollLeft" }],
            [4, { kind: "Payload", name: "extra" }],
          ]),
        }]]),
      }),
    );
    expect(renderer.apply([mount(1, 1)])).toEqual([]);
    const [scroller] = root.elements("cf-vscroll");
    scroller.dispatch(
      new CustomEvent("cf-scroll", {
        detail: {
          scrollTop: 120,
          scrollHeight: 800,
          clientHeight: 240,
          scrollLeft: 15,
          extra: "ignored",
        },
      }),
    );
    expect(events.map((e) => e.payload)).toEqual([{
      scrollTop: 120,
      scrollHeight: 800,
      clientHeight: 240,
    }]);
  });
});
