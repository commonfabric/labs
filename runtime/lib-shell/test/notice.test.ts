import { expect } from "@std/expect";
import { Window } from "happy-dom";

import { beforeEach, describe, it } from "@commonfabric/test-support/test";

import { pageNotice } from "../src/row/notice.ts";

// The module reads these as a browser's globals. The browser tests in
// `runtime/shell/test/` cover what a person sees: this document has no layout,
// no open modal dialog and no slot.
const page = new Window({ url: "http://localhost/" });
Object.assign(globalThis, {
  document: page.document,
  getComputedStyle: page.getComputedStyle.bind(page),
  HTMLElement: page.HTMLElement,
  MutationObserver: page.MutationObserver,
  ShadowRoot: page.ShadowRoot,
});

describe("notice", () => {
  describe("pageNotice()", () => {
    let root: HTMLElement;

    const texts = () =>
      [...document.querySelectorAll("[role=alert]")].map((message) =>
        message.textContent
      );
    const columns = () => document.querySelectorAll(".cf-notices").length;
    const dismiss = () =>
      document.querySelector<HTMLButtonElement>(".cf-notices button")!;

    beforeEach(() => {
      document.body.innerHTML = "<main><button>Buy</button></main>";
      document.documentElement.style.scrollPaddingTop = "";
      root = document.querySelector("main")!;
    });

    it("adds nothing to the page before the first message", () => {
      pageNotice(root).hide();
      expect(columns()).toBe(0);
    });

    it("shows a message as text in an alert outside the view", () => {
      pageNotice(root).show("<b>One</b> loaf is left.");
      expect(texts()).toEqual(["<b>One</b> loaf is left."]);
      expect(root.querySelector("[role=alert]")).toBeNull();
    });

    it("replaces the earlier message with a new alert", () => {
      const notice = pageNotice(root);
      notice.show("One loaf is left.");
      const first = document.querySelector("[role=alert]");
      notice.show("One loaf is left.");
      expect(texts()).toEqual(["One loaf is left."]);
      expect(document.querySelector("[role=alert]")).not.toBe(first);
    });

    it("keeps the messages of several views in one column", () => {
      const other = document.createElement("section");
      document.body.append(other);
      const first = pageNotice(root);
      const second = pageNotice(other);
      first.show("One loaf is left.");
      second.show("The shop is closed.");
      expect(texts()).toEqual(["One loaf is left.", "The shop is closed."]);
      expect(columns()).toBe(1);
      first.hide();
      expect(texts()).toEqual(["The shop is closed."]);
      second.hide();
      expect(columns()).toBe(0);
    });

    it("describes the button that dismisses a message by its text", () => {
      pageNotice(root).show("One loaf is left.");
      const described = dismiss().getAttribute("aria-describedby")!;
      expect(document.getElementById(described)?.textContent).toBe(
        "One loaf is left.",
      );
      dismiss().click();
      expect(columns()).toBe(0);
    });

    it("leaves the focus in place on a pointer press on the button", () => {
      pageNotice(root).show("One loaf is left.");
      const press = new page.MouseEvent("mousedown", { cancelable: true });
      dismiss().dispatchEvent(press as unknown as MouseEvent);
      expect(press.defaultPrevented).toBe(true);
    });

    it("returns the focus from the button to the pressed control", () => {
      const buy = root.querySelector("button")!;
      buy.focus();
      pageNotice(root).show("One loaf is left.");
      dismiss().focus();
      dismiss().click();
      expect(document.activeElement).toBe(buy);
    });

    it("returns the focus to a control in a shadow tree", () => {
      const control = document.createElement("div");
      const inner = document.createElement("button");
      const tree = control.attachShadow({ mode: "open" });
      tree.append(inner);
      root.append(control);
      inner.focus();
      pageNotice(root).show("One loaf is left.");
      dismiss().focus();
      expect(tree.activeElement).toBeNull();
      dismiss().click();
      expect(tree.activeElement).toBe(inner);
    });

    it("leaves the focus of a person who moved on", () => {
      const field = document.createElement("input");
      root.append(field);
      root.querySelector("button")!.focus();
      const notice = pageNotice(root);
      notice.show("One loaf is left.");
      field.focus();
      notice.hide();
      expect(document.activeElement).toBe(field);
    });

    it("removes the message when the view leaves the page", async () => {
      pageNotice(root).show("One loaf is left.");
      root.append(document.createElement("p"));
      await Promise.resolve();
      expect(columns()).toBe(1);
      root.remove();
      await Promise.resolve();
      expect(columns()).toBe(0);
    });

    it("removes the message when the component around the view leaves the page", async () => {
      const component = document.createElement("div");
      component.attachShadow({ mode: "open" }).append(root);
      document.body.append(component);
      pageNotice(root).show("One loaf is left.");
      expect(texts()).toEqual(["One loaf is left."]);
      component.remove();
      await Promise.resolve();
      expect(columns()).toBe(0);
    });

    it("starts below the bar that the page reserves room for", () => {
      const top = () =>
        document.querySelector(".cf-notices")!.getAttribute("style");
      const notice = pageNotice(root);
      notice.show("One loaf is left.");
      expect(top()).not.toContain("90px");
      notice.hide();
      document.documentElement.style.scrollPaddingTop = "90px";
      notice.show("One loaf is left.");
      expect(top()).toContain("90px");
    });
  });
});
