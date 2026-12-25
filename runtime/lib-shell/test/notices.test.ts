import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  addReport,
  showReportsOf,
  unsavedNotices,
} from "../src/row/notices.ts";

/** An element with the few operations that the notices use. */
class TestElement {
  #parent?: TestElement;
  readonly #children: TestElement[] = [];
  readonly ownerDocument = { createElement: () => new TestElement() };
  textContent = "";

  setAttribute() {}

  get isConnected() {
    return !!this.#parent;
  }

  append(child: TestElement) {
    child.remove();
    child.#parent = this;
    this.#children.push(child);
  }

  prepend(child: TestElement) {
    child.remove();
    child.#parent = this;
    this.#children.unshift(child);
  }

  remove() {
    this.#parent?.drop(this);
    this.#parent = undefined;
  }

  drop(child: TestElement) {
    this.#children.splice(this.#children.indexOf(child), 1);
  }

  /** The texts in the element, from the top. */
  get texts(): string[] {
    return this.#children.flatMap((c) => c.texts).concat(
      this.textContent || [],
    );
  }
}

describe("unsavedNotices", () => {
  it("keeps each text until the view closes", () => {
    const page = new TestElement();
    const unsaved = unsavedNotices(page as unknown as HTMLElement);
    for (const text of ["Milk", "Eggs"]) {
      const notice = new TestElement();
      notice.textContent = text;
      unsaved.show(notice as unknown as HTMLElement);
    }
    expect(page.texts).toEqual(["Eggs", "Milk"]);
    unsaved.close();
    expect(page.texts).toEqual([]);
  });
});

describe("addReport", () => {
  it("shows a report only while its person was the last to mount a view", () => {
    const page = new TestElement();
    const body = page as unknown as HTMLElement;
    const lose = (text: string, owner: string) => {
      const report = new TestElement();
      report.textContent = text;
      addReport(report as unknown as HTMLElement, owner, body);
    };
    showReportsOf("avery", body);
    lose("Milk", "avery");
    expect(page.texts).toEqual(["Milk"]);
    showReportsOf("robin", body);
    // The answer for this text came after the other person had mounted a view.
    lose("Eggs", "avery");
    expect(page.texts).toEqual([]);
    showReportsOf("avery", body);
    expect(page.texts).toEqual(["Milk", "Eggs"]);
  });

  it("forgets a report that the application has removed", () => {
    const page = new TestElement();
    const body = page as unknown as HTMLElement;
    const report = new TestElement();
    report.textContent = "Bread";
    addReport(report as unknown as HTMLElement, "casey", body);
    showReportsOf("casey", body);
    expect(page.texts).toEqual(["Bread"]);
    report.remove();
    showReportsOf("robin", body);
    showReportsOf("casey", body);
    expect(page.texts).toEqual([]);
  });
});
