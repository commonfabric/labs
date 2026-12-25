import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { unsavedNotices } from "../src/row/notices.ts";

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
