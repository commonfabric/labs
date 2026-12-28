import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  componentBindings,
  type EventBinding,
  isUrlParameter,
  type RendererOptions,
  type RenderEvent,
  type TemplateNode,
} from "../src/mod.ts";
import { binding, fixture, key, mount, setHole, template } from "./fixtures.ts";

const names = new Map([[0, "topic"], [1, "panel"], [2, ""], [3, "7"]]);
const text = { kind: "ComponentProperty", property: "value" } as const;

/** Declares the element with the event a session-local handler gets. */
function parameter(
  name = 0,
  prediction: EventBinding["prediction"] = { kind: "SessionLocal" },
  literal?: number,
): TemplateNode {
  return {
    kind: "Component",
    component: "cf-url-param",
    children: [],
    properties: new Map([
      ["name", { kind: "Constant", value: name }],
      [
        "value",
        literal === undefined
          ? { kind: "Hole", hole: 0 }
          : { kind: "Constant", value: literal },
      ],
    ]),
    events: new Map([["cf-change", {
      ...binding(),
      arguments: new Map([[0, { kind: "Payload", name: "detail" }]]),
      prediction,
    }]]),
  };
}

/** Mounts one element on a page whose URL starts with the given parameters. */
function page(entries: [string, string][] = []) {
  const query = new Map(entries);
  const events: RenderEvent[] = [];
  const options: RendererOptions = {
    components: componentBindings,
    isPage: (id) => id === 1,
    onEvent: (event) => events.push(event),
    urlParameters: {
      read: (name) => query.get(name),
      write(name, value) {
        if (value === undefined) query.delete(name);
        else query.set(name, value);
      },
    },
  };
  const { root, renderer } = fixture(options);
  renderer.registerTemplate(key(1), template(parameter(), [text]), names);
  return { query, events, root, renderer };
}

describe("url-parameter", () => {
  describe("isUrlParameter()", () => {
    it("returns `true` for a short lowercase name", () => {
      for (const name of ["topic", "q", "utm_source", "a-1", "a".repeat(32)]) {
        expect(isUrlParameter(name), name).toBe(true);
      }
    });

    it("returns `false` for a name the shell reserves or a link cannot hold", () => {
      for (
        const name of [
          "",
          "panel",
          "k",
          "cf-x",
          "Topic",
          "1a",
          "a b",
          "a=b",
          "a".repeat(33),
          undefined,
        ]
      ) expect(isUrlParameter(name), String(name)).toBe(false);
    });
  });

  describe("cf-url-param", () => {
    it("keeps a second subscription from reading or writing the page URL", async () => {
      const { query, events, renderer } = page([["topic", "42"]]);
      expect(renderer.apply([
        mount(2, 1, { kind: "root", subId: 2 }),
        setHole(2, 0, "part"),
        setHole(2, 0, "changed"),
      ])).toEqual([]);
      await Promise.resolve();
      expect(events).toEqual([]);
      expect(query.get("topic")).toBe("42");
    });

    it("writes each value the pattern displays and removes an empty one", () => {
      const { query, events, renderer } = page();
      expect(renderer.apply([mount(1, 1), setHole(1, 0, "")])).toEqual([]);
      expect([...query]).toEqual([]);
      renderer.apply([setHole(1, 0, "42")]);
      expect([...query]).toEqual([["topic", "42"]]);
      renderer.apply([setHole(1, 0, "")]);
      expect([...query]).toEqual([]);
      expect(events).toEqual([]);
    });

    it("sends the link's value once and keeps it in the URL until the pattern answers", async () => {
      const { query, events, renderer } = page([["topic", "42"]]);
      renderer.apply([mount(1, 1), setHole(1, 0, "")]);
      expect(events).toEqual([]);
      await Promise.resolve();
      expect(events).toEqual([{
        instance: 1,
        subId: 1,
        bindingIndex: 0,
        eventType: "cf-change",
        handles: {},
        payload: { detail: "42" },
      }]);
      renderer.apply([setHole(1, 0, "")]);
      expect(query.get("topic")).toBe("42");
      renderer.apply([setHole(1, 0, "42")]);
      renderer.apply([setHole(1, 0, "")]);
      expect(query.has("topic")).toBe(false);
      await Promise.resolve();
      expect(events.length).toBe(1);
    });

    it("sends nothing when the pattern already displays the link's value", async () => {
      const { query, events, renderer } = page([["topic", "42"]]);
      renderer.apply([mount(1, 1), setHole(1, 0, "42")]);
      await Promise.resolve();
      expect(events).toEqual([]);
      expect(query.get("topic")).toBe("42");
    });

    it("treats a literal value like a displayed one", async () => {
      for (
        const { literal, link, sent, left } of [
          { literal: 2, link: "42", sent: ["42"], left: "42" },
          { literal: 3, link: "42", sent: ["42"], left: "42" },
          { literal: 3, link: "7", sent: [], left: "7" },
          { literal: 3, link: undefined, sent: [], left: "7" },
          { literal: 2, link: "", sent: [], left: undefined },
        ]
      ) {
        const { query, events, renderer } = page(
          link === undefined ? [] : [["topic", link]],
        );
        renderer.registerTemplate(
          key(4),
          template(parameter(0, { kind: "SessionLocal" }, literal)),
          names,
        );
        expect(renderer.apply([mount(1, 4)])).toEqual([]);
        await new Promise((resolve) => setTimeout(resolve, 0));
        expect(events.map(({ payload }) => payload?.detail)).toEqual(sent);
        expect(query.get("topic")).toBe(left);
      }
    });

    it("ignores the URL for a literal value in a nested template", async () => {
      const { query, events, renderer } = page([["topic", "42"]]);
      renderer.registerTemplate(
        key(4),
        template(parameter(0, { kind: "SessionLocal" }, 3)),
        names,
      );
      renderer.registerTemplate(
        key(2),
        template({ kind: "Application", sub_plan: 1, bindings: new Map() }),
      );
      renderer.apply([
        mount(1, 2),
        mount(2, 4, { kind: "slot", instance: 1, slot: 0 }),
      ]);
      await new Promise((resolve) => setTimeout(resolve, 0));
      expect(events).toEqual([]);
      expect([...query]).toEqual([["topic", "42"]]);
    });

    it("sends nothing when a script raises the element's change event", () => {
      const { events, root, renderer } = page();
      renderer.apply([mount(1, 1), setHole(1, 0, "")]);
      root.elements("cf-url-param")[0].dispatch(
        new CustomEvent("cf-change", { detail: { value: "42" } }),
      );
      expect(events).toEqual([]);
    });

    it("neither reads nor writes the URL from a nested template", async () => {
      const { query, events, renderer } = page([["topic", "42"]]);
      renderer.registerTemplate(
        key(2),
        template({ kind: "Application", sub_plan: 1, bindings: new Map() }),
      );
      renderer.apply([
        mount(1, 2),
        mount(2, 1, { kind: "slot", instance: 1, slot: 0 }),
        setHole(2, 0, "7"),
      ]);
      await Promise.resolve();
      expect(events).toEqual([]);
      expect([...query]).toEqual([["topic", "42"]]);
    });

    it("refuses a reserved name and an event the server would receive", () => {
      for (
        const node of [
          parameter(1),
          parameter(0, { kind: "ConfirmedOnly" }),
          parameter(0, { kind: "Predict", holes: new Set() }),
        ]
      ) {
        const { renderer } = page();
        renderer.registerTemplate(key(3), template(node, [text]), names);
        expect(renderer.apply([mount(1, 3)])[0]).toMatchObject({
          kind: "invalid-template",
          message: "Invalid URL parameter",
        });
      }
    });
  });
});
