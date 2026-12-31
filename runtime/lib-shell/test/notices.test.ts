import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { LimitNotice, unsavedNotices } from "../src/row/notices.ts";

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
    unsaved.close();
    unsaved.replaceView();
    unsaved.show(new TestElement() as unknown as HTMLElement);
    expect(page.texts).toEqual(["Reopened"]);
  });
});

describe("LimitNotice", () => {
  /** A page whose first element can be the message about a limit. */
  function page() {
    const status = {
      role: "",
      textContent: "",
      isConnected: false,
      setAttribute(_name: string, value: string) {
        this.role = value;
      },
      remove() {
        this.isConnected = false;
      },
    };
    const root = {
      prepend: (element: { isConnected: boolean }) => {
        element.isConnected = true;
      },
    };
    return { status, limit: new LimitNotice(root, status) };
  }

  it("names the limit in the page's place, as a status", () => {
    const { limit, status } = page();
    expect(limit.shown).toBe(false);
    limit.show({ limit: "rows", value: 65_536n });
    expect(limit.shown).toBe(true);
    expect(status.role).toBe("status");
    expect(status.textContent).toContain("because it reached the limit");
  });

  it("stays while the browser asks again, and goes with the answer", () => {
    const { limit } = page();
    limit.show({ limit: "rows", value: 65_536n });
    limit.update(true);
    expect(limit.shown).toBe(true);
    limit.update(false);
    expect(limit.shown).toBe(false);
  });

  it("is shown again after another refusal", () => {
    const { limit } = page();
    limit.show({ limit: "rows", value: 65_536n });
    limit.update(false);
    limit.show({ limit: "rows", value: 65_536n });
    expect(limit.shown).toBe(true);
    limit.remove();
    expect(limit.shown).toBe(false);
  });
});
