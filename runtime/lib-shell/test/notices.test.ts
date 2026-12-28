import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { unsavedNotices } from "../src/row/notices.ts";

/** An element with the few operations that the notices use. */
class TestElement {
  #parent?: TestElement;
  readonly #children: TestElement[] = [];
  readonly ownerDocument = { createElement: () => new TestElement() };
  textContent = "";

  get parentNode() {
    return this.#parent;
  }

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

  replaceChildren(...children: TestElement[]) {
    for (const child of [...this.#children]) child.remove();
    for (const child of children) this.append(child);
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
  it("leaves a removed notice out of the next view", () => {
    const page = new TestElement();
    const unsaved = unsavedNotices(page as unknown as HTMLElement);
    const notice = new TestElement();
    notice.textContent = "Milk";
    unsaved.show(notice as unknown as HTMLElement);
    notice.parentNode!.remove();
    unsaved.replaceView();
    expect(page.texts).toEqual([]);
  });

  it("keeps each text until the mount closes", () => {
    const page = new TestElement();
    const unsaved = unsavedNotices(page as unknown as HTMLElement);
    for (const text of ["Milk", "Eggs"]) {
      const notice = new TestElement();
      notice.textContent = text;
      unsaved.show(notice as unknown as HTMLElement);
    }
    expect(page.texts).toEqual(["Eggs", "Milk"]);
    unsaved.replaceView();
    expect(page.texts).toEqual(["Eggs", "Milk"]);
    const replacement = new TestElement();
    replacement.textContent = "Reopened";
    unsaved.replaceView(replacement as unknown as HTMLElement);
    expect(page.texts).toEqual(["Eggs", "Milk", "Reopened"]);
    // The caller can go on showing what the person still sees.
    const left = unsaved.close() as unknown as TestElement[];
    expect(left.flatMap((alert) => alert.texts)).toEqual(["Eggs", "Milk"]);
    expect(unsaved.close()).toEqual([]);
    unsaved.replaceView();
    unsaved.show(new TestElement() as unknown as HTMLElement);
    expect(page.texts).toEqual(["Reopened"]);
  });
});
