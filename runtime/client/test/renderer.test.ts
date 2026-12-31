import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import type {
  Change,
  DomContainer,
  DomElement,
  DomHost,
  InstanceRef,
  ListRef,
  RenderEvent,
  TemplateNode,
} from "../src/mod.ts";
import {
  binding,
  element,
  fixture,
  insert,
  key,
  listNode,
  mount,
  setHole,
  template,
} from "./fixtures.ts";

const list: ListRef = { instance: 1, list: 0 };

describe("Renderer", () => {
  describe("template mounts", () => {
    it("discloses the name that a component property receives", () => {
      const disclosures: Record<string, string>[] = [];
      const { root, renderer } = fixture({
        onReview({ disclosed }) {
          disclosures.push(disclosed);
          return undefined;
        },
      });
      const literal = {
        kind: "literal",
        name: "",
        fields: ["green", "yellow"].map((name) => ({
          kind: "string",
          name,
          fields: [],
        })),
      };
      const shape = {
        kind: "union",
        name: "",
        fields: [{ kind: "number", name: "", fields: [] }, literal],
      };
      renderer.registerTemplate(
        key(1),
        template({
          kind: "Fragment",
          children: [
            {
              kind: "Component",
              component: "cf-textarea",
              properties: new Map([["value", {
                kind: "Hole",
                hole: 0,
                shape,
              }]]),
              events: new Map(),
              children: [],
            },
            element("button", [], [
              ["data-ui-pattern", { kind: "Constant", value: 0 }],
              ["data-ui-event-integrity", { kind: "Constant", value: 0 }],
              ["data-ui-action", { kind: "Constant", value: 1 }],
            ], [["click", {
              ...binding(),
              target: {
                kind: "Reviewed",
                handler: 1,
                node: 1,
                templateHash: "review",
                discloses: [0],
              },
            }]]),
          ],
        }, [{ kind: "ComponentProperty", property: "value" }]),
        new Map([[0, "Card"], [1, "Save"]]),
      );
      const set = (value: unknown) => {
        expect(renderer.apply(
          [
            { kind: "SetHole", instance: 1, hole: 0, value },
          ] as Parameters<typeof renderer.apply>[0],
        )).toEqual([]);
        root.elements("button")[0].dispatch(new Event("focusin"));
      };
      expect(renderer.apply([mount(1, 1)])).toEqual([]);
      set({ tag: 1, payload: 1 });
      set({ tag: 0, payload: 3 });
      expect(disclosures).toEqual([{ 0: "yellow" }, { 0: "3" }]);
    });

    it("reviews each row in its core-assigned window and the root in slot zero", () => {
      const reviews: [number, string | undefined, number][] = [];
      const { root, renderer } = fixture({
        onReview({ subId, owningRow, windowId, action, pattern, integrity }) {
          expect({ action, pattern, integrity }).toEqual({
            action: "PlaceOrder",
            pattern: "Orders",
            integrity: ["Orders", "Displayed"],
          });
          reviews.push([subId, owningRow, windowId]);
          return undefined;
        },
      });
      const constants = new Map([[0, "Orders"], [1, "Orders Displayed"], [
        2,
        "PlaceOrder",
      ]]);
      const button = element("button", [], [
        ["data-ui-pattern", { kind: "Constant", value: 0 }],
        ["data-ui-event-integrity", { kind: "Constant", value: 1 }],
        ["data-ui-action", { kind: "Constant", value: 2 }],
      ], [["click", {
        ...binding(),
        target: {
          kind: "Reviewed",
          handler: 1,
          node: 3,
          templateHash: "review",
          discloses: [],
        },
      }]]);
      renderer.registerTemplate(
        key(1),
        template({
          kind: "Fragment",
          children: [button, listNode, { ...listNode, windowId: 2 }, listNode],
        }),
        constants,
      );
      renderer.registerTemplate(key(2), template(button), constants);
      expect(renderer.apply([
        mount(1, 1),
        ...insert(list, 2, "a"),
        ...insert({ instance: 1, list: 1 }, 3, "b"),
        ...insert({ instance: 1, list: 2 }, 4, "c"),
        mount(5, 1, { kind: "root", subId: 2 }),
        ...insert({ instance: 5, list: 0 }, 6, "c"),
      ])).toEqual([]);
      for (const element of root.elements("button")) {
        element.setAttribute("data-ui-action", "CancelOrder");
        element.dispatch(new Event("focusin"));
      }
      expect(reviews).toEqual([
        [1, undefined, 0],
        [1, "a", 7],
        [1, "b", 2],
        [1, "c", 7],
        [2, undefined, 0],
        [2, "c", 7],
      ]);
    });

    it("allows @ in a query or fragment and rejects userinfo and backslashes", () => {
      const { root, renderer } = fixture();
      renderer.registerTemplate(
        key(1),
        template(
          element("a", [{ kind: "Hole", hole: 1 }], [["href", {
            kind: "Hole",
            hole: 0,
          }]]),
          [{ kind: "OutsideLink" }, { kind: "Text" }],
        ),
      );
      expect(renderer.apply([mount(1, 1), setHole(1, 1, "Visit")])).toEqual([]);
      for (
        const [url, allowed] of [
          ["https://example.com?email=a@b.com", true],
          ["https://example.com#section@1", true],
          ["http://example.com", true],
          ["mailto:team@example.org?subject=Hello%20there", true],
          ["TEL:+15550123", true],
          ["mailto:", false],
          ["tel://invalid", false],
          ["javascript:alert(1)", false],
          ["data:text/plain,hi", false],
          ["blob:https://example.com/id", false],
          ["file:///bad", false],
          ["cf://example.com", false],
          ["not a URL", false],
          ["https://", false],
          ["http://user:pass@example.com", false],
          ["https://user@example.com", false],
          ["https://@example.com", false],
          ["https://example.com\\path", false],
        ] as const
      ) {
        expect(renderer.apply([setHole(1, 0, url)])).toEqual([]);
        expect(root.elements("a")).toHaveLength(allowed ? 1 : 0);
        expect(root.textContent).toBe("Visit");
      }
    });

    it("gives an outside link its current address and none once it is withheld", () => {
      const { root, renderer } = fixture();
      renderer.registerTemplate(
        key(1),
        template(
          element("div", [
            element("a", [{ kind: "Hole", hole: 1 }], [["href", {
              kind: "Hole",
              hole: 0,
            }]]),
          ]),
          [{ kind: "OutsideLink" }, { kind: "Text" }],
        ),
      );
      expect(renderer.apply([mount(1, 1), setHole(1, 1, "Visit")])).toEqual([]);
      for (const path of ["first", "second"]) {
        const url = `https://example.com/${path}`;
        expect(renderer.apply([setHole(1, 0, url)])).toEqual([]);
        const [link] = root.descendants("a");
        expect(link.getAttribute("href")).toBe(url);
        expect(link.getAttribute("rel")).toBe("noopener noreferrer");
        expect(link.getAttribute("target")).toBe("_blank");
      }
      const [link] = root.descendants("a");
      expect(renderer.apply([setHole(1, 0, "")])).toEqual([]);
      expect(root.descendants("a")).toHaveLength(0);
      expect(link.getAttribute("href")).toBeNull();
    });

    it("retains the children when a destination is withheld and resets an empty title", () => {
      const titles: (string | undefined)[] = [];
      const { root, renderer } = fixture({
        isPage: (id) => id === 1,
        onTitleChange: (title) => titles.push(title),
      });
      renderer.registerTemplate(
        key(1),
        template(
          element("div", [
            element("a", [{ kind: "Hole", hole: 1 }], [["href", {
              kind: "Hole",
              hole: 0,
            }]]),
          ]),
          [{ kind: "InsideLink" }, { kind: "Text" }, { kind: "Title" }],
        ),
      );
      expect(
        renderer.apply([
          mount(1, 1),
          setHole(1, 0, undefined),
          setHole(1, 1, "Private"),
          setHole(1, 2, "<Home>"),
          mount(2, 1, { kind: "root", subId: 2 }),
          setHole(2, 2, "Card"),
          { kind: "Unmount", instance: 2 },
        ]),
      ).toEqual([]);
      expect(root.descendants("a")).toHaveLength(0);
      expect(root.textContent).toBe("Private");
      expect(
        renderer.apply([
          setHole(1, 0, "invalid"),
          setHole(1, 1, "Public"),
          setHole(1, 2, ""),
        ]),
      ).toEqual([]);
      expect(root.descendants("a")).toHaveLength(0);
      expect(root.textContent).toBe("Public");
      expect(titles).toEqual(["<Home>", undefined]);
    });
    it("patches children of a component that exposes a string content property", () => {
      const { root, renderer } = fixture();
      renderer.registerTemplate(
        key(1),
        template({
          kind: "Component",
          component: "cf-chat-message",
          properties: new Map(),
          events: new Map(),
          children: [{ kind: "Hole", hole: 0 }],
        }, [{ kind: "Text" }]),
      );
      expect(renderer.apply([mount(1, 1), setHole(1, 0, "patched")]))
        .toEqual([]);
      const [message] = root.elements("cf-chat-message");
      expect(message.content).toBe("");
      expect(message.textContent).toBe("patched");
    });

    it("patches children within a native template fragment", () => {
      const { root, renderer } = fixture();
      renderer.registerTemplate(
        key(1),
        template(
          element("template", [{ kind: "Hole", hole: 0 }]),
          [{ kind: "Text" }],
        ),
      );
      expect(renderer.apply([mount(1, 1), setHole(1, 0, "inert")])).toEqual([]);
      const [node] = root.elements("template");
      expect(node.childNodes).toEqual([]);
      expect(typeof node.content === "object" && node.content.textContent)
        .toBe("inert");
    });

    it("clones one blueprint across 100 mounts and applies five independent view columns", () => {
      const { document, root, renderer } = fixture();
      const values = ["one", "two", "", "\ud800", "é\udc00😀"];
      renderer.registerTemplate(
        key(1),
        template(
          element(
            "div",
            values.map((_, hole) => element("span", [{ kind: "Hole", hole }])),
          ),
          values.map(() => ({ kind: "Text" })),
        ),
      );
      const changes = Array.from(
        { length: 100 },
        (_, instance) => mount(instance, 1),
      );
      expect(renderer.apply(changes)).toEqual([]);
      expect(document.operations.elements).toEqual([
        "main",
        "template",
        "div",
        ...Array(5).fill("span"),
      ]);
      expect(root.elements("div").length).toBe(100);

      expect(
        renderer.apply(values.map((value, hole) => setHole(0, hole, value))),
      ).toEqual([]);
      expect(root.elements("div")[0].elements().map((node) => node.textContent))
        .toEqual(values);
      expect(root.elements("div")[1].textContent).toBe("");
    });

    it("shares template numbers across plans with distinct blueprints", () => {
      const { root, renderer } = fixture(undefined, true, false);
      renderer.registerTemplate(key(1), template(element("p")));
      renderer.registerTemplate(key(1, "other"), template(element("aside")));
      expect(renderer.apply([
        mount(1, 1),
        {
          kind: "Mount",
          instance: 2,
          templateKey: key(1, "other"),
          parent: { kind: "root", subId: 1 },
        },
      ])).toEqual([]);
      expect(root.elements().map((node) => node.localName)).toEqual([
        "p",
        "aside",
      ]);
    });

    it("writes exactly the addressed text node in a 50-item list", () => {
      const { document, root, renderer } = fixture();
      renderer.registerTemplate(key(1), template(listNode));
      renderer.registerTemplate(
        key(2),
        template(element("span", [{ kind: "Hole", hole: 0 }]), [
          { kind: "Text" },
        ]),
      );
      expect(renderer.apply([
        mount(1, 1),
        ...Array.from(
          { length: 50 },
          (_, index) => insert(list, index + 2, String(index)),
        ).flat(),
      ])).toEqual([]);
      const items = root.elements("span");
      document.reset();

      expect(renderer.apply([setHole(24, 0, "changed")])).toEqual([]);
      expect(document.operations.writes.length).toBe(1);
      expect(document.operations.writes[0]).toBe(items[22].childNodes[0]);
      expect(items.map((item) => item.textContent).filter(Boolean)).toEqual([
        "changed",
      ]);
      expect(document.operations.clones).toBe(0);
      expect(document.operations.elements).toEqual([]);
    });
  });

  describe("keyed lists", () => {
    for (const atomic of [true, false]) {
      for (const fragmented of [false, true]) {
        const shape = fragmented ? "fragment" : "single element";
        const method = atomic ? "atomic" : "ordinary";
        it(`keeps a live selection and nested component state in a ${shape} with ${method} moves`, () => {
          const { document, root, renderer } = fixture(undefined, atomic);
          const children = [
            element("cf-test-passive-state", [{
              kind: "Text",
              value: "first",
            }]),
            element("span", [{ kind: "Text", value: "second" }]),
          ];
          renderer.registerTemplate(key(1), template(listNode));
          renderer.registerTemplate(
            key(2),
            template(
              fragmented
                ? {
                  kind: "Fragment",
                  children: [element("div", [children[0]]), children[1]],
                }
                : element("div", children),
            ),
          );
          expect(renderer.apply([
            mount(1, 1),
            ...insert(list, 2, "a"),
            ...insert(list, 3, "b"),
          ])).toEqual([]);
          const [first, second] = root.elements("div");
          const [state] = first.elements("cf-test-passive-state");
          const label = fragmented
            ? root.elements("span")[0]
            : first.elements("span")[0];
          state.value = "local state";
          const start = state.childNodes[0];
          const end = label.childNodes[0];
          document.select(start, 1, end, 3);
          const selection = document.getSelection()!;
          const selected = selection.getRangeAt();
          document.reset();

          expect(renderer.apply([{ kind: "ListMove", list, key: "a" }]))
            .toEqual([]);
          expect(root.elements("div")[0]).toBe(second);
          expect(root.elements("div")[1]).toBe(first);
          expect(first.elements("cf-test-passive-state")[0]).toBe(state);
          expect(state.value).toBe("local state");
          expect(selection.anchorNode).toBe(start);
          expect(selection.anchorOffset).toBe(1);
          expect(selection.focusNode).toBe(end);
          expect(selection.focusOffset).toBe(3);
          expect(selection.getRangeAt()).toBe(selected);
          expect(selected.startContainer).toBe(start);
          expect(selected.endContainer).toBe(end);
          expect([selected.startOffset, selected.endOffset]).toEqual([1, 3]);
          expect(
            atomic ? document.operations.moves : document.operations.inserts,
          )
            .toBeGreaterThan(0);
          expect(
            atomic ? document.operations.inserts : document.operations.moves,
          )
            .toBe(0);

          document.reset();
          expect(renderer.apply([{ kind: "ListMove", list, key: "a" }]))
            .toEqual([]);
          expect(document.operations.moves).toBe(0);
          expect(document.operations.inserts).toBe(0);
        });
      }

      it(`preserves the edited fragment and nested application with ${atomic ? "atomic" : "ordinary"} DOM moves`, () => {
        const { document, root, renderer } = fixture(undefined, atomic);
        renderer.registerTemplate(key(1), template(listNode));
        renderer.registerTemplate(
          key(2),
          template({
            kind: "Fragment",
            children: [
              element("input"),
              { kind: "Application", sub_plan: 1, bindings: new Map() },
              element("span", [{ kind: "Hole", hole: 0 }]),
            ],
          }, [{ kind: "Text" }]),
        );
        renderer.registerTemplate(
          key(3),
          template(
            element("b", [{ kind: "Hole", hole: 0 }]),
            [{ kind: "Text" }],
          ),
        );
        expect(renderer.apply([
          mount(1, 1),
          ...insert(list, 2, "first"),
          ...insert(list, 3, "provisional", "first"),
          setHole(2, 0, "first"),
          setHole(3, 0, "second"),
          mount(4, 3, { kind: "slot", instance: 3, slot: 0 }),
          setHole(4, 0, "nested"),
        ])).toEqual([]);
        const [input, other] = root.elements("input");
        const [nested] = root.elements("b");
        const [label] = root.elements("span");
        input.focus();
        input.value = "composing";
        input.selectionStart = 2;
        input.selectionEnd = 5;
        input.scrollTop = 17;
        input.dispatch(new Event("compositionstart", { bubbles: true }));
        const selectedText = root.elements("span")[1].childNodes[0];
        const selected = document.select(selectedText, 0, selectedText, 3);
        document.reset();

        expect(renderer.apply([{ kind: "ListMove", list, key: "provisional" }]))
          .toEqual([]);
        expect(root.elements().map((node) => node.textContent)).toEqual([
          "",
          "first",
          "",
          "nested",
          "second",
        ]);
        expect(root.elements("input")[0]).toBe(other);
        expect(root.elements("input")[1]).toBe(input);
        expect(root.elements("span")[1]).toBe(label);
        expect(root.elements("b")[0]).toBe(nested);
        expect(document.activeElement).toBe(input);
        expect(selected.startContainer).toBe(selectedText);
        expect(selected.endContainer).toBe(selectedText);
        expect([selected.startOffset, selected.endOffset]).toEqual([0, 3]);
        expect([
          input.value,
          input.selectionStart,
          input.selectionEnd,
          input.scrollTop,
        ]).toEqual([
          "composing",
          2,
          5,
          17,
        ]);
        expect(document.operations.elements).toEqual([]);
        expect(document.operations.clones).toBe(0);
        expect(document.operations.removes).toBe(0);

        expect(
          renderer.apply([{
            kind: "ListMove",
            list,
            key: "provisional",
            before: "first",
          }]),
        ).toEqual([]);
        expect(root.elements("input")[0]).toBe(input);
        expect(document.activeElement).toBe(input);
        document.reset();

        expect(
          renderer.apply([{
            kind: "Rekey",
            list,
            from: "provisional",
            to: "confirmed",
          }]),
        ).toEqual([]);
        expect(root.elements("input")[0]).toBe(input);
        expect(document.activeElement).toBe(input);
        expect(document.operations).toEqual({
          elements: [],
          clones: 0,
          inserts: 0,
          moves: 0,
          removes: 0,
          writes: [],
        });
        // The server put the matching creation after the other row.
        expect(renderer.apply([{ kind: "ListMove", list, key: "confirmed" }]))
          .toEqual([]);
        expect(root.elements("input")[1]).toBe(input);
        expect(document.activeElement).toBe(input);
        expect(input.value).toBe("composing");
        expect([input.selectionStart, input.selectionEnd]).toEqual([2, 5]);
        expect(
          renderer.apply([{ kind: "ListRemove", list, key: "provisional" }]),
        ).toEqual([
          { kind: "unknown-target", changeIndex: 0 },
        ]);
        expect(renderer.apply([{ kind: "ListRemove", list, key: "confirmed" }]))
          .toEqual([]);
        expect(root.elements().map((node) => node.textContent)).toEqual([
          "",
          "first",
        ]);
        expect(renderer.apply([setHole(4, 0, "removed")])).toEqual([
          { kind: "unknown-target", changeIndex: 0 },
        ]);
      });
    }

    for (const fragmented of [false, true]) {
      const shape = fragmented ? "fragment" : "single element";
      for (
        const { api, atomic } of [
          { api: "setBaseAndExtent", atomic: true },
          { api: "setBaseAndExtent", atomic: false },
          { api: "extend", atomic: false },
          { api: "range", atomic: false },
        ] as const
      ) {
        const behavior = api === "range"
          ? "restores the range of a backwards selection"
          : "keeps the endpoints and held range of a backwards selection";
        const method = atomic ? "moveBefore" : "insertBefore";
        it(`${behavior} across reordered ${shape} items with ${method} and ${api}`, () => {
          const { document, root, renderer } = fixture(undefined, atomic);
          const label = element("span", [{ kind: "Text", value: "label" }]);
          renderer.registerTemplate(key(1), template(listNode));
          renderer.registerTemplate(
            key(2),
            template(
              fragmented
                ? { kind: "Fragment", children: [label, element("b")] }
                : label,
            ),
          );
          expect(renderer.apply([
            mount(1, 1),
            ...insert(list, 2, "a"),
            ...insert(list, 3, "b"),
          ])).toEqual([]);
          const [first, second] = root.elements("span");
          const [focus] = first.childNodes;
          const [anchor] = second.childNodes;
          document.select(focus, 1, anchor, 3, {
            backwards: true,
            api,
          });
          const selection = document.getSelection()!;
          const held = selection.getRangeAt();

          expect(renderer.apply([{ kind: "ListMove", list, key: "a" }]))
            .toEqual([]);

          expect(root.elements("span")[0]).toBe(second);
          expect(root.elements("span")[1]).toBe(first);
          const selected = selection.getRangeAt();
          if (api !== "range") {
            expect(selection.anchorNode).toBe(anchor);
            expect(selection.anchorOffset).toBe(3);
            expect(selection.focusNode).toBe(focus);
            expect(selection.focusOffset).toBe(1);
            expect(selected).not.toBe(held);
          }
          expect(selected.startContainer).toBe(anchor);
          expect(selected.endContainer).toBe(focus);
          expect([selected.startOffset, selected.endOffset]).toEqual([3, 1]);
          expect(held.startContainer).toBe(anchor);
          expect(held.endContainer).toBe(focus);
          expect([held.startOffset, held.endOffset]).toEqual([3, 1]);
        });
      }

      for (const atomic of [true, false]) {
        const behavior = atomic
          ? "runs only the move callback on the relocated component"
          : "keeps the focused sibling connected as another item moves past it";
        it(`${behavior} in a ${shape} item`, () => {
          const { document, root, renderer } = fixture(undefined, atomic);
          const component = element("cf-test-state", [element("input")]);
          renderer.registerTemplate(key(1), template(listNode));
          renderer.registerTemplate(
            key(2),
            template(
              fragmented
                ? { kind: "Fragment", children: [component, element("b")] }
                : element("div", [component]),
            ),
          );
          expect(renderer.apply([
            mount(1, 1),
            ...insert(list, 2, "a"),
            ...insert(list, 3, "b"),
          ])).toEqual([]);
          const items = () =>
            fragmented
              ? root.elements("cf-test-state")
              : root.elements("div").flatMap((item) =>
                item.elements("cf-test-state")
              );
          const [first, second] = items();
          const stateful = atomic ? first : second;
          const [input] = stateful.elements("input");
          input.focus();
          stateful.value = "local state";
          expect(stateful.lifecycle).toEqual(["connected"]);

          expect(renderer.apply([{ kind: "ListMove", list, key: "a" }]))
            .toEqual([]);

          expect(items()[0]).toBe(second);
          expect(items()[1]).toBe(first);
          expect(document.activeElement).toBe(input);
          expect(stateful.value).toBe("local state");
          expect(stateful.lifecycle).toEqual(
            atomic ? ["connected", "moved"] : ["connected"],
          );
          if (!atomic) {
            expect(first.lifecycle).toEqual([
              "connected",
              "disconnected",
              "connected",
            ]);
          }
        });
      }
    }

    for (const placed of [0, 3]) {
      it(`disposes a failed list insertion after placing ${placed} fragment nodes and continues the batch`, () => {
        const subscriptions = new Set<DomElement>();
        const { document, root, renderer } = fixture({
          components: {
            bindProperty: (element) => {
              subscriptions.add(element);
              return {
                write() {},
                dispose: () => subscriptions.delete(element),
              };
            },
          },
        });
        const component: TemplateNode = {
          kind: "Component",
          component: "cf-subscription",
          children: [],
          events: new Map([["click", binding()]]),
          properties: new Map([["label", { kind: "Hole", hole: 0 }]]),
        };
        const label = element("span", [{ kind: "Hole", hole: 0 }]);
        renderer.registerTemplate(key(1), template(listNode));
        renderer.registerTemplate(
          key(2),
          template({ kind: "Fragment", children: [component, listNode] }, [
            { kind: "ComponentProperty", property: "label" },
          ]),
        );
        renderer.registerTemplate(
          key(3),
          template(component, [
            { kind: "ComponentProperty", property: "label" },
          ]),
        );
        renderer.registerTemplate(key(4), template(label, [{ kind: "Text" }]));
        expect(renderer.apply([
          mount(1, 1),
          ...insert(list, 2, "existing", undefined, 4),
          mount(3, 2, { kind: "list-item", list }),
          ...insert({ instance: 3, list: 0 }, 4, "nested", undefined, 3),
        ])).toEqual([]);
        expect(subscriptions.size).toBe(2);
        const existing = [...root.childNodes];
        document.failPlacementAfter = placed;

        expect(renderer.apply([
          { kind: "ListInsert", list, key: "new", item: 3, before: "existing" },
          { kind: "ListRemove", list, key: "new" },
          setHole(3, 0, "discarded parent"),
          setHole(4, 0, "discarded child"),
          setHole(2, 0, "batch continued"),
        ])).toEqual([
          {
            kind: "invalid-template",
            changeIndex: 0,
            templateKey: key(2),
            message: "Could not insert list item",
          },
          { kind: "unknown-target", changeIndex: 1 },
          { kind: "unknown-target", changeIndex: 2 },
          { kind: "unknown-target", changeIndex: 3 },
        ]);
        expect([...subscriptions]).toEqual([]);
        expect(root.childNodes.length).toBe(existing.length);
        existing.forEach((node, index) =>
          expect(root.childNodes[index]).toBe(node)
        );
        expect(root.textContent).toBe("batch continued");

        expect(renderer.apply([
          ...insert(list, 3, "new", "existing", 4),
          setHole(3, 0, "retried item. "),
        ])).toEqual([]);
        expect(root.textContent).toBe("retried item. batch continued");
      });
    }

    it("keeps existing items when a rekey collides or a move has an unknown destination", () => {
      const { document, root, renderer } = fixture();
      renderer.registerTemplate(key(1), template(listNode));
      renderer.registerTemplate(key(2), template(element("span")));
      expect(
        renderer.apply([
          mount(1, 1),
          ...insert(list, 2, "a"),
          ...insert(list, 3, "b"),
        ]),
      ).toEqual([]);
      const [first, second] = root.elements();
      document.reset();
      expect(renderer.apply([
        { kind: "Rekey", list, from: "a", to: "b" },
        { kind: "ListMove", list, key: "b", before: "missing" },
        { kind: "ListMove", list, key: "a", before: "a" },
        { kind: "ListMove", list, key: "a", before: "b" },
      ])).toEqual([
        { kind: "invalid-change", changeIndex: 0 },
        { kind: "unknown-target", changeIndex: 1 },
      ]);
      expect(root.elements()[0]).toBe(first);
      expect(root.elements()[1]).toBe(second);
      expect(document.operations.moves).toBe(0);
    });
  });

  describe("region and slot lifecycle", () => {
    it("moves member controls with their keys and replaces minimum text at the same anchor", () => {
      const events: RenderEvent[] = [];
      const { root, renderer } = fixture({
        onEvent: (event) => events.push(event),
      });
      renderer.registerTemplate(key(1), template(listNode));
      renderer.registerTemplate(
        key(2),
        template({
          kind: "MemberView",
          member: 0,
          interface: 0,
          view: 0,
        }),
      );
      for (const [index, value] of ["red", "blue"].entries()) {
        renderer.registerTemplate(
          key(index + 3),
          template(
            element("button", [{ kind: "Text", value }], [], [[
              "click",
              binding(),
            ]]),
          ),
        );
      }
      const slot = (
        instance: number,
      ) => ({ kind: "slot", instance, slot: 0 } as const);
      const minimum = (text?: string): Change => ({
        kind: "Minimum",
        instance: 4,
        slot: 0,
        text,
      });
      expect(renderer.apply([
        mount(1, 1),
        ...insert(list, 2, "a"),
        ...insert(list, 3, "b"),
        ...insert(list, 4, "c"),
        mount(5, 3, slot(2)),
        mount(6, 4, slot(3)),
        minimum("title"),
      ])).toEqual([]);
      const [red] = root.elements("button");
      red.dispatch(new Event("click"));
      expect(renderer.apply([
        { kind: "ListMove", list, key: "a" },
        minimum("<b>text</b>"),
      ])).toEqual([]);
      expect(root.textContent).toBe("blue<b>text</b>red");
      expect(root.elements("b")).toHaveLength(0);
      expect(root.elements("button")[1]).toBe(red);
      red.dispatch(new Event("click"));
      expect(renderer.apply([mount(7, 4, slot(4))])).toEqual([
        { kind: "invalid-change", changeIndex: 0 },
      ]);
      expect(renderer.apply([
        minimum(),
        mount(7, 4, slot(4)),
        { kind: "ListRemove", list, key: "a" },
      ])).toEqual([]);
      red.dispatch(new Event("click"));
      expect(events.map((event) => event.instance)).toEqual([5, 5]);
      expect(root.textContent).toBe("blueblue");
    });

    it("shows a failed list in its place and leaves the list beside it", () => {
      const { root, document, renderer } = fixture();
      const first = { instance: 1, list: 0 };
      const second = { instance: 1, list: 1 };
      renderer.registerTemplate(
        key(1),
        template(element("main", [listNode, element("p", [listNode])])),
      );
      renderer.registerTemplate(
        key(2),
        template(element("span", [{ kind: "Hole", hole: 0 }]), [
          { kind: "Text" },
        ]),
      );
      renderer.registerTemplate(key(3), template(element("input")));
      const reason = (reason: "loading" | "failed" | undefined): Change => ({
        kind: "ListReason",
        list: second,
        reason,
      });
      expect(renderer.apply([
        mount(1, 1),
        ...insert(first, 2, "draft", undefined, 3),
        ...insert(second, 3, "row"),
        setHole(3, 0, "Rye"),
      ])).toEqual([]);
      const [main] = root.elements("main");
      const [input] = main.elements("input");
      input.focus();
      input.value = "typed";
      const failed = "This list is not available.";
      for (
        const [change, text] of [
          [[{ kind: "ListRemove", list: second, key: "row" }], ""],
          [[reason("failed")], failed],
          [[reason("failed")], failed],
          [[reason("loading")], ""],
          [[reason("failed")], failed],
          [
            [
              ...insert(second, 4, "row"),
              setHole(4, 0, "Oat"),
              reason(undefined),
            ],
            "Oat",
          ],
        ] satisfies [Change[], string][]
      ) {
        expect(renderer.apply(change)).toEqual([]);
        expect(main.elements("p")[0].textContent).toBe(text);
        expect(main.elements("input")[0]).toBe(input);
        expect(document.activeElement).toBe(input);
        expect(input.value).toBe("typed");
      }
    });

    it("shows a failed list of a drawing or a selection in an element", () => {
      for (
        const [parent, child] of [["svg", "text"], ["select", "option"]]
      ) {
        const { root, renderer } = fixture();
        renderer.registerTemplate(
          key(1),
          template(element(parent, [listNode])),
        );
        const change = (reason?: "failed"): Change => ({
          kind: "ListReason",
          list: { instance: 1, list: 0 },
          reason,
        });
        expect(renderer.apply([mount(1, 1), change("failed")])).toEqual([]);
        const [shown] = root.elements(parent);
        const [notice] = shown.elements(child);
        expect(notice.textContent).toBe("This list is not available.");
        expect(notice.namespaceURI).toBe(shown.namespaceURI);
        expect(renderer.apply([change()])).toEqual([]);
        expect(shown.elements(child)).toEqual([]);
      }
    });

    it("finds the instance that shows the same template in the same rows", () => {
      const { renderer } = fixture();
      const screen = template({
        kind: "Fragment",
        children: [
          listNode,
          listNode,
          { kind: "Region", selector: 0, arms: new Map([[0, 2]]) },
          { kind: "MemberView", member: 3, interface: 0, view: 0 },
        ],
      });
      const row = (list: number, id: number, name: string, templateId = 2) =>
        insert({ instance: 1, list }, id, name, undefined, templateId);
      const show = (...rows: Change[][]) => {
        renderer.registerTemplate(key(1), screen);
        renderer.registerTemplate(key(2), template(element("i")));
        renderer.registerTemplate(key(3), template(element("b")));
        expect(renderer.apply([
          mount(1, 1),
          ...rows.flat(),
          { kind: "SetRegion", instance: 1, region: 0, arm: 0 },
          mount(6, 2, { kind: "slot", instance: 1, slot: 0 }),
        ])).toEqual([]);
      };
      const region = { instance: 1, region: 0 };
      show(row(0, 2, "a"), row(1, 3, "a"), row(0, 4, "b"));
      const places = [1, 2, 3, 4, region].map((ref) => renderer.place(ref));
      expect(new Set(places).size).toBe(5);
      // The page does not know the row of an embedded view.
      expect(renderer.place(6)).toBeUndefined();
      expect(renderer.place(9)).toBeUndefined();
      expect(renderer.find(undefined)).toBeUndefined();
      renderer.clear();
      expect(renderer.find(places[0])).toBeUndefined();
      // The first list has a new row, and the row "b" another template.
      show(row(0, 2, "new"), row(0, 3, "a"), row(1, 4, "a"), row(0, 5, "b", 3));
      expect(places.map((place) => renderer.find(place))).toEqual([
        1,
        3,
        4,
        undefined,
        region,
      ]);
      // Two instances at one place cannot be told apart.
      expect(renderer.apply([mount(8, 1)])).toEqual([]);
      expect(renderer.find(places[0])).toBeUndefined();
    });

    it("separates matching row keys by type and subscription", () => {
      const { renderer } = fixture();
      renderer.registerTemplate(key(1), template(listNode));
      renderer.registerTemplate(key(2), template(element("i")));
      expect(renderer.apply([
        mount(1, 1),
        ...insert(list, 2, 1n),
        ...insert(list, 3, 1),
        ...insert(list, 4, "1"),
        mount(5, 1, { kind: "root", subId: 2 }),
        ...insert({ instance: 5, list: 0 }, 6, 1n),
      ])).toEqual([]);
      for (const ref of [2, 3, 4, 6]) {
        expect(renderer.find(renderer.place(ref))).toBe(ref);
      }
    });

    it("binds each editor to the painted template that contains it", () => {
      const bound: [InstanceRef, number, number, boolean][] = [];
      const { renderer } = fixture({
        bindEditor(_element, { instance, key, top }, hole) {
          bound.push([instance, key.templateId, hole, top]);
          return undefined;
        },
      });
      const editor = (hole: number): TemplateNode => ({
        kind: "Component",
        component: "cf-code-editor",
        children: [],
        events: new Map(),
        properties: new Map([["value", { kind: "Hole", hole }]]),
      });
      const value = { kind: "ComponentProperty", property: "value" } as const;
      renderer.registerTemplate(
        key(1),
        template({
          kind: "Fragment",
          children: [
            editor(0),
            listNode,
            { kind: "Region", selector: 0, arms: new Map([[0, 3]]) },
            { kind: "MemberView", member: 3, interface: 0, view: 0 },
          ],
        }, [value]),
      );
      renderer.registerTemplate(key(2), template(editor(1), [value, value]));
      renderer.registerTemplate(key(3), template(editor(0), [value]));
      const parts = (instance: number, item: number): Change[] => [
        ...insert({ instance, list: 0 }, item, "a"),
        { kind: "SetRegion", instance, region: 0, arm: 0 },
      ];
      expect(renderer.apply([mount(1, 1), ...parts(1, 2)])).toEqual([]);
      expect(bound).toEqual([
        [1, 1, 0, true],
        [2, 2, 1, false],
        [{ instance: 1, region: 0 }, 3, 0, false],
      ]);
      bound.length = 0;
      expect(renderer.apply([
        mount(3, 1, { kind: "slot", instance: 1, slot: 0 }),
        ...parts(3, 4),
      ])).toEqual([]);
      expect(bound).toEqual([
        [3, 1, 0, false],
        [4, 2, 1, false],
        [{ instance: 3, region: 0 }, 3, 0, false],
      ]);
    });

    it("disposes constant and hole subscriptions on ListRemove, SetRegion, and Unmount", () => {
      const callbacks = new Set<() => void>();
      const calls: string[] = [];
      const disposals: string[] = [];
      const { renderer } = fixture({
        components: {
          bindProperty: (_element, property) => {
            let label = "";
            const callback = () => calls.push(label);
            callbacks.add(callback);
            return {
              write(value) {
                label = `${property} ${value}`;
              },
              dispose() {
                disposals.push(label);
                callbacks.delete(callback);
              },
            };
          },
        },
      });
      const region: InstanceRef = { instance: 1, region: 0 };
      const setArm = (arm: number | undefined): Change => ({
        kind: "SetRegion",
        instance: 1,
        region: 0,
        arm,
      });
      renderer.registerTemplate(
        key(1),
        template({
          kind: "Fragment",
          children: [listNode, {
            kind: "Region",
            selector: 0,
            arms: new Map([[0, 2]]),
          }],
        }),
      );
      renderer.registerTemplate(
        key(2),
        template({
          kind: "Component",
          component: "cf-subscription",
          children: [],
          events: new Map(),
          properties: new Map([
            ["label", { kind: "Hole", hole: 0 }],
            ["caption", { kind: "Constant", value: 0 }],
          ]),
        }, [{ kind: "ComponentProperty", property: "label" }]),
        new Map([[0, "fixed"]]),
      );
      expect(renderer.apply([
        mount(1, 1),
        ...insert(list, 2, "removed"),
        ...insert(list, 3, "unmounted"),
        setArm(0),
        setHole(2, 0, "removed"),
        setHole(3, 0, "unmounted"),
        setHole(region, 0, "replaced"),
      ])).toEqual([]);
      const publish = () => {
        calls.length = 0;
        for (const callback of callbacks) callback();
        return calls;
      };
      expect(publish()).toEqual([
        "label removed",
        "caption fixed",
        "label unmounted",
        "caption fixed",
        "label replaced",
        "caption fixed",
      ]);

      expect(renderer.apply([{ kind: "ListRemove", list, key: "removed" }]))
        .toEqual([]);
      expect(publish()).toEqual([
        "label unmounted",
        "caption fixed",
        "label replaced",
        "caption fixed",
      ]);
      expect(renderer.apply([setArm(undefined)])).toEqual([]);
      expect(publish()).toEqual(["label unmounted", "caption fixed"]);
      expect(renderer.apply([{ kind: "Unmount", instance: 1 }])).toEqual([]);
      expect(publish()).toEqual([]);
      expect(disposals).toEqual([
        "label removed",
        "caption fixed",
        "label replaced",
        "caption fixed",
        "label unmounted",
        "caption fixed",
      ]);
    });

    for (const failure of ["bind", "insert"] as const) {
      it(`disposes bindings and releases the instance ID when a mount fails to ${failure}`, () => {
        const subscriptions = new Set<string>();
        let fail = failure === "bind";
        const { root, renderer } = fixture({
          components: {
            bindProperty: (_element, property) => {
              if (fail && property === "caption") {
                throw new Error("binding failed");
              }
              subscriptions.add(property);
              return {
                write() {},
                dispose: () => {
                  subscriptions.delete(property);
                },
              };
            },
          },
        });
        renderer.registerTemplate(
          key(1),
          template({
            kind: "Component",
            component: "cf-subscription",
            children: [],
            events: new Map(),
            properties: new Map([
              ["label", { kind: "Hole", hole: 0 }],
              ["caption", { kind: "Constant", value: 0 }],
            ]),
          }, [{ kind: "ComponentProperty", property: "label" }]),
          new Map([[0, "fixed"]]),
        );
        const insertBefore = root.insertBefore.bind(root);
        if (failure === "insert") {
          root.insertBefore = (node, before) => {
            insertBefore(node, before);
            throw new Error("insertion failed");
          };
        }
        expect(renderer.apply([mount(1, 1)])).toEqual([{
          kind: "invalid-template",
          changeIndex: 0,
          templateKey: key(1),
          message: `Could not ${failure} template`,
        }]);
        expect([...subscriptions]).toEqual([]);
        expect(root.childNodes).toEqual([]);

        fail = false;
        root.insertBefore = insertBefore;
        expect(renderer.apply([mount(1, 1)])).toEqual([]);
        expect([...subscriptions]).toEqual(["label", "caption"]);
      });
    }

    it("keeps the same arm and recursively replaces it when the arm changes", () => {
      const events: RenderEvent[] = [];
      const { document, root, renderer } = fixture({
        onEvent: (event) => events.push(event),
      });
      const region: InstanceRef = { instance: 1, region: 0 };
      const nested: ListRef = { instance: region, list: 0 };
      const setArm = (arm: number | undefined): Change => ({
        kind: "SetRegion",
        instance: 1,
        region: 0,
        arm,
      });
      renderer.registerTemplate(
        key(1),
        template({
          kind: "Region",
          selector: 0,
          arms: new Map([[0, 3]]),
          default: 4,
        }),
      );
      renderer.registerTemplate(
        key(2),
        template(
          element("button", [{ kind: "Hole", hole: 0 }], [], [[
            "click",
            binding(),
          ]]),
          [{ kind: "Text" }],
        ),
      );
      renderer.registerTemplate(
        key(3),
        template({
          kind: "Fragment",
          children: [
            element("button", [{ kind: "Hole", hole: 0 }], [], [[
              "click",
              binding(),
            ]]),
            listNode,
          ],
        }, [{ kind: "Text" }]),
      );
      renderer.registerTemplate(
        key(4),
        template({ kind: "Text", value: "fallback" }),
      );
      expect(renderer.apply([
        mount(1, 1),
        setArm(0),
        setHole(region, 0, "arm"),
        ...insert(nested, 2, "nested"),
        setHole(2, 0, "item"),
      ])).toEqual([]);
      const [arm, item] = root.elements("button");
      arm.dispatch(new Event("click"));
      item.dispatch(new Event("click"));
      expect(events.map((event) => event.instance)).toEqual([region, 2]);
      expect(root.textContent).toBe("armitem");
      document.reset();

      expect(renderer.apply([setArm(0)])).toEqual([]);
      expect(root.elements("button")[0]).toBe(arm);
      expect(document.operations.clones).toBe(0);
      expect(document.operations.removes).toBe(0);
      expect(renderer.apply([setArm(undefined), setHole(2, 0, "removed")]))
        .toEqual([
          { kind: "unknown-target", changeIndex: 1 },
        ]);
      expect(root.textContent).toBe("fallback");
      expect([
        arm.listeners.get("click")?.size,
        item.listeners.get("click")?.size,
      ]).toEqual([0, 0]);
    });

    it("unmounts nested lists, explicit region children, applications, member views, and staged items", () => {
      const { root, renderer } = fixture();
      renderer.registerTemplate(
        key(1),
        template({
          kind: "Fragment",
          children: [
            listNode,
            { kind: "Region", selector: 0, arms: new Map() },
            { kind: "Application", sub_plan: 0, bindings: new Map() },
            { kind: "MemberView", member: 1, interface: 0, view: 0 },
          ],
        }),
      );
      renderer.registerTemplate(
        key(2),
        template(
          element("button", [{ kind: "Hole", hole: 0 }], [], [[
            "click",
            binding(),
          ]]),
          [{ kind: "Text" }],
        ),
      );
      expect(renderer.apply([
        mount(1, 1),
        ...insert(list, 2, "kept"),
        mount(3, 2, { kind: "region", instance: 1, region: 0 }),
        mount(4, 2, { kind: "slot", instance: 1, slot: 0 }),
        mount(5, 2, { kind: "slot", instance: 1, slot: 1 }),
        mount(6, 2, { kind: "list-item", list }),
      ])).toEqual([]);
      const buttons = root.elements("button");
      expect(buttons.map((node) => node.listeners.get("click")?.size)).toEqual([
        1,
        1,
        1,
        1,
      ]);
      expect(renderer.apply([{ kind: "Unmount", instance: 1 }])).toEqual([]);
      expect(root.childNodes).toEqual([]);
      expect(buttons.map((node) => node.listeners.get("click")?.size)).toEqual([
        0,
        0,
        0,
        0,
      ]);
      expect(
        renderer.apply(
          [1, 2, 3, 4, 5, 6].map((instance) => setHole(instance, 0, "gone")),
        ),
      )
        .toEqual(
          Array.from(
            { length: 6 },
            (_, changeIndex) => ({ kind: "unknown-target", changeIndex }),
          ),
        );
      expect(renderer.apply([mount(6, 2)])).toEqual([]);
      renderer.dispose();
      expect(root.childNodes).toEqual([]);
      expect(root.captures.get("compositionstart")?.size).toBe(0);
    });
  });

  it("accepts a native browser document through the DOM interface", () => {
    const compatible: [Document, HTMLElement, ShadowRoot] extends
      [DomHost, DomContainer, DomContainer] ? true : false = true;
    expect(compatible).toBe(true);
  });
});
