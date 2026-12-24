import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { addReport, notices, showReportsOf } from "../src/row/notices.ts";

/** An element with the few operations that the notices use. */
class TestElement {
  #parent?: TestElement;
  readonly #children: TestElement[] = [];
  readonly ownerDocument = { createElement: () => new TestElement() };
  textContent = "";

  setAttribute() {}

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

/** Returns an empty page, its notices and a way to report unsaved text. */
function setup() {
  const page = new TestElement();
  const shown = notices(page as unknown as HTMLElement);
  const lose = (text: string) => {
    const notice = new TestElement();
    notice.textContent = text;
    shown.unsaved(notice as unknown as HTMLElement);
  };
  return { page, shown, lose };
}

describe("notices", () => {
  it("keeps each unsaved text through the outcomes of later actions", () => {
    const { page, shown, lose } = setup();
    lose("Milk");
    shown.refused("Only an owner can do this.");
    lose("Eggs");
    expect(page.texts).toEqual(["Eggs", "Only an owner can do this.", "Milk"]);
    shown.settled();
    expect(page.texts).toEqual(["Eggs", "Milk"]);
  });

  it("shows only the last refusal", () => {
    const { page, shown } = setup();
    shown.refused("Enter a title.");
    shown.refused("Only an owner can do this.");
    expect(page.texts).toEqual(["Only an owner can do this."]);
  });

  it("leaves nothing behind when the view closes", () => {
    const { page, shown, lose } = setup();
    lose("Milk");
    shown.refused("Enter a title.");
    shown.close();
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
});
