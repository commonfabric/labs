import { expect } from "@std/expect";
import { FakeTime } from "@std/testing/time";

import { describe, it } from "@commonfabric/test-support/test";

import { RefusalNotice } from "../src/row/refusal.ts";

/** A page whose first element can be the message. */
function page() {
  const shown: (string | null)[] = [];
  const alert = {
    role: "",
    textContent: "",
    setAttribute(_name: string, value: string) {
      this.role = value;
    },
    remove() {
      shown.length = 0;
    },
  };
  const notice = new RefusalNotice({
    prepend: ({ textContent }: Pick<Element, "textContent">) =>
      shown.splice(0, 1, textContent),
  }, alert);
  return { alert, notice, shown };
}

describe("RefusalNotice", () => {
  it("shows the last message as an alert", () => {
    const { alert, notice, shown } = page();
    notice.show("Choose a room");
    notice.show("The page changed");
    expect(alert.role).toBe("alert");
    expect(shown).toEqual(["The page changed"]);
  });

  describe(".committed()", () => {
    it("removes the message for an event made after it appeared", () => {
      using time = new FakeTime(1_000);
      const { notice, shown } = page();
      notice.show("The page changed");
      time.tick(1);
      notice.committed(Date.now());
      expect(shown).toEqual([]);
    });

    it("keeps the message for an event made before it, or by nobody here", () => {
      using _time = new FakeTime(1_000);
      const { notice, shown } = page();
      notice.show("The page changed");
      notice.committed(999);
      notice.committed(1_000);
      notice.committed(undefined);
      expect(shown).toEqual(["The page changed"]);
    });

    it("keeps a later message for an event made between the two", () => {
      using time = new FakeTime(1_000);
      const { notice, shown } = page();
      notice.show("Choose a room");
      time.tick(20);
      notice.show("The page changed");
      notice.committed(1_010);
      expect(shown).toEqual(["The page changed"]);
    });
  });

  it("removes the message when its view closes", () => {
    const { notice, shown } = page();
    notice.show("The page changed");
    notice.remove();
    expect(shown).toEqual([]);
  });
});
