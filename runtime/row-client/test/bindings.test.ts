/// <reference lib="deno.unstable" />

import { expect } from "@std/expect";
import { walk } from "@std/fs/walk";

import { describe, it } from "@commonfabric/test-support/test";

import {
  bindButton,
  bindCheckbox,
  bindSelect,
  bindTextField,
  componentBindings,
} from "../src/mod.ts";
import { testDom } from "./dom.ts";

/** Captures only events delivered to a handle. */
function record<T>() {
  const events: T[] = [];
  return {
    events,
    send(value: T) {
      events.push(value);
    },
  };
}

/** Keeps host and editor values separate, as in the registered controls. */
function field(tag: string) {
  const { document } = testDom();
  const inner = document.createElement(
    tag === "cf-input" ? "input" : "textarea",
  );
  const host = Object.assign(document.createElement(tag), {
    shadowRoot: { querySelector: () => inner },
  });
  const edits = record<string>();
  const submits = record<string>();
  const handle = bindTextField(host, edits, submits);
  return { host, inner, edits, submits, handle };
}

/** Checks static imports, re-exports and literal dynamic imports. */
const imports: Deno.lint.Plugin = {
  name: "row-client",
  rules: {
    boundary: {
      create(context) {
        const check = (node: Deno.lint.Node, value: unknown) => {
          if (
            typeof value === "string" &&
            /(?:^|\/)(runtime-client|runner|html)(?:\/|$)/.test(value)
          ) {
            context.report({ node, message: value });
          }
        };
        return {
          ImportDeclaration: (node) => check(node, node.source.value),
          ExportNamedDeclaration: (node) => check(node, node.source?.value),
          ExportAllDeclaration: (node) => check(node, node.source.value),
          ImportExpression: (node) => {
            if (node.source.type === "Literal") check(node, node.source.value);
          },
        };
      },
    },
  },
};

describe("bindings", () => {
  for (const tag of ["cf-input", "cf-textarea"]) {
    describe(tag, () => {
      it("defers the latest core reset and suppresses Enter during composition", () => {
        const { host, inner, edits, submits, handle } = field(tag);
        host.dispatch(new Event("compositionstart"));
        inner.value = "日本";
        host.dispatch(
          new CustomEvent("cf-input", { detail: { value: inner.value } }),
        );
        host.dispatch(new CustomEvent("cf-submit"));
        handle.write("earlier");
        handle.write("");
        expect(inner.value).toBe("日本");
        expect(host.value).toBe("");
        expect(submits.events).toEqual([]);
        expect(edits.events).toEqual([]);
        host.dispatch(new Event("compositionend"));
        expect(inner.value).toBe("");
        expect(edits.events).toEqual([]);
        inner.value = "next";
        host.dispatch(
          new CustomEvent("cf-submit", { detail: { value: "old" } }),
        );
        expect(submits.events).toEqual(["next"]);
      });

      it("delivers the composed edit once when no core write supersedes it", () => {
        const { host, inner, edits } = field(tag);
        host.dispatch(new Event("compositionstart"));
        for (const value of ["あ", "愛"]) {
          inner.value = value;
          host.dispatch(new CustomEvent("cf-input", { detail: { value } }));
          host.dispatch(new Event("input"));
        }
        host.dispatch(new Event("compositionend"));
        expect(edits.events).toEqual(["愛"]);
      });

      it("resets the inner editor even when the property is already empty", () => {
        const { host, inner, handle } = field(tag);
        for (const value of ["", undefined]) {
          inner.value = "unsent";
          expect(host.value).toBe("");
          handle.write(value);
          expect(inner.value).toBe("");
        }
      });

      it("delivers one event per gesture and stops on disposal", () => {
        const { host, edits, handle } = field(tag);
        for (const value of ["a", "ab"]) {
          host.dispatch(new Event("input"));
          host.dispatch(new CustomEvent("cf-input", { detail: { value } }));
          host.dispatch(new CustomEvent("cf-change", { detail: { value } }));
          host.dispatch(new Event("change"));
        }
        handle.dispose();
        host.dispatch(
          new CustomEvent("cf-input", { detail: { value: "abc" } }),
        );
        expect(edits.events).toEqual(["a", "ab"]);
      });
    });
  }

  it("ignores edits from nested controls and values on activation", () => {
    const { host, edits, submits } = field("cf-input");
    const select = host.dom.createElement("cf-select");
    const checkbox = host.dom.createElement("cf-checkbox");
    const child = host.dom.createElement("cf-input");
    const choices = record<string>();
    const checks = record<boolean>();
    bindSelect(select, choices);
    bindCheckbox(checkbox, checks);
    host.insertBefore(select, null);
    select.insertBefore(checkbox, null);
    checkbox.insertBefore(child, null);
    for (const type of ["cf-input", "cf-change", "cf-submit"]) {
      child.dispatch(
        new CustomEvent(type, {
          bubbles: true,
          detail: { value: "child", checked: true },
        }),
      );
    }
    expect([edits.events, submits.events, choices.events, checks.events])
      .toEqual([[], [], [], []]);
    const click = new CustomEvent("click", { detail: { value: "ignored" } });
    host.dispatch(click);
    expect(componentBindings.readHandle?.(host, click, "value")).toEqual({
      handled: false,
    });
  });

  it("respects a component's deferred change event", () => {
    const host = testDom().document.createElement("cf-input");
    const edits = record<string>();
    bindTextField(host, edits, undefined, "cf-change");
    host.dispatch(new CustomEvent("cf-input", { detail: { value: "a" } }));
    expect(edits.events).toEqual([]);
    host.dispatch(new CustomEvent("cf-change", { detail: { value: "ab" } }));
    host.dispatch(new Event("change"));
    expect(edits.events).toEqual(["ab"]);
  });

  it("keeps selections inside a tab panel separate from tab changes", () => {
    const { document } = testDom();
    const tabs = document.createElement("cf-tabs");
    const select = document.createElement("cf-select");
    tabs.insertBefore(select, null);
    const changes = record<string>();
    const selection = bindSelect(tabs, changes);
    selection.write("first");
    select.dispatch(
      new CustomEvent("cf-change", {
        bubbles: true,
        detail: { value: "nested" },
      }),
    );
    tabs.dispatch(new CustomEvent("cf-change", { detail: { value: "next" } }));
    selection.dispose();
    expect(changes.events).toEqual(["next"]);
  });

  it("binds selection, checks and button activation with one semantic event apiece", () => {
    const { document } = testDom();
    const select = document.createElement("cf-select");
    const checkbox = document.createElement("cf-checkbox");
    const button = document.createElement("cf-button");
    const choices = record<string>();
    const checks = record<boolean>();
    const clicks = record<Event>();
    const choice = bindSelect(select, choices);
    const check = bindCheckbox(checkbox, checks);
    const activation = bindButton(button, clicks);
    choice.write("first");
    check.write(true);
    activation.write(true);
    expect(select.value).toBe("first");
    expect(checkbox.checked).toBe(true);
    expect(Reflect.get(button, "disabled")).toBe(true);
    activation.write(undefined);
    expect(Reflect.get(button, "disabled")).toBe(false);
    select.dispatch(
      new CustomEvent("cf-change", { detail: { value: "other" } }),
    );
    select.dispatch(new Event("change"));
    checkbox.dispatch(
      new CustomEvent("cf-change", { detail: { checked: false } }),
    );
    checkbox.dispatch(new Event("change"));
    button.dispatch(new Event("click"));
    choice.dispose();
    check.dispose();
    activation.dispose();
    button.dispatch(new Event("click"));
    expect(choices.events).toEqual(["other"]);
    expect(checks.events).toEqual([false]);
    expect(clicks.events).toHaveLength(1);
  });

  it("reads the live editor on submit and delegates unrelated handle names", () => {
    const { host, inner } = field("cf-input");
    inner.value = "buffered";
    const event = new CustomEvent("cf-submit", { detail: { value: "old" } });
    host.dispatch(event);
    expect(componentBindings.readHandle?.(host, event, "value")).toEqual({
      handled: true,
      value: "buffered",
    });
    expect(componentBindings.readHandle?.(host, event, "other")).toEqual({
      handled: false,
    });
  });

  it("keeps runtime-client, runner and html imports out of every row-client source module", async () => {
    const src = new URL("../src/", import.meta.url);
    const errors: string[] = [];
    for await (
      const file of walk(src, {
        exts: [".ts", ".tsx", ".js", ".jsx", ".mjs"],
        includeDirs: false,
      })
    ) {
      const source = await Deno.readTextFile(file.path);
      for (
        const diagnostic of Deno.lint.runPlugin(imports, file.path, source)
      ) {
        errors.push(file.path + " imports " + diagnostic.message);
      }
    }
    expect(errors).toEqual([]);
  });
});
