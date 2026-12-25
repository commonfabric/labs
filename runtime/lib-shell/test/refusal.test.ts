import { expect } from "@std/expect";
import { FakeTime } from "@std/testing/time";

import { describe, it } from "@commonfabric/test-support/test";

import { RefusalNotice } from "../src/row/refusal.ts";

/** A page whose first element can be the message. */
function page(onTop = false, isConnected = true) {
  const shown: (string | null)[] = [];
  const alert = {
    role: "",
    popover: "",
    textContent: "",
    isConnected,
    raised: 0,
    setAttribute(name: "popover" | "role", value: string) {
      this[name] = value;
    },
    showPopover() {
      this.raised++;
    },
    remove() {
      shown.length = 0;
    },
  };
  const notice = new RefusalNotice(
    {
      prepend: ({ textContent }: Pick<Element, "textContent">) =>
        shown.splice(0, 1, textContent),
    },
    alert,
    onTop,
  );
  return { alert, notice, shown };
}

describe("RefusalNotice", () => {
  it("shows the last message as an alert", () => {
    const { alert, notice, shown } = page();
    notice.show("Choose a room");
    notice.show("The page changed");
    expect(alert.role).toBe("alert");
    expect(shown).toEqual(["The page changed"]);
    expect(alert.popover).toBe("");
    expect(alert.raised).toBe(0);
  });

  it("raises each message over the view when the host asks for it", () => {
    const { alert, notice } = page(true);
    notice.show("Choose a room");
    notice.show("The page changed");
    expect(alert.role).toBe("alert");
    expect(alert.popover).toBe("manual");
    expect(alert.raised).toBe(2);
  });

  it("does not raise a message in a page that is closed", () => {
    const { alert, notice } = page(true, false);
    notice.show("The page changed");
    expect(alert.raised).toBe(0);
  });

  describe(".settle()", () => {
    it("removes the message for an event made after it appeared", () => {
      using _time = new FakeTime(1_000);
      const { notice, shown } = page();
      notice.show("The page changed");
      notice.made("later", 1_001);
      notice.settle({ clientEventId: "later", kind: "committed" });
      expect(shown).toEqual([]);
    });

    it("keeps the message for an event made before it, or by nobody here", () => {
      using _time = new FakeTime(1_000);
      const { notice, shown } = page();
      notice.made("earlier", 999);
      notice.made("refused", 1_000);
      notice.show("The page changed");
      for (const clientEventId of ["earlier", "refused", "elsewhere"]) {
        notice.settle({ clientEventId, kind: "committed" });
      }
      expect(shown).toEqual(["The page changed"]);
    });

    it("keeps a later message for an event made between the two", () => {
      using time = new FakeTime(1_000);
      const { notice, shown } = page();
      notice.show("Choose a room");
      notice.made("between", 1_010);
      time.tick(20);
      notice.show("The page changed");
      notice.settle({ clientEventId: "between", kind: "committed" });
      expect(shown).toEqual(["The page changed"]);
    });

    it("waits for the outcome of an event that is sent again", () => {
      using _time = new FakeTime(1_000);
      const { notice, shown } = page();
      notice.show("The page changed");
      notice.made("later", 1_001);
      notice.settle({ clientEventId: "later", kind: "busy" });
      expect(shown).toEqual(["The page changed"]);
      notice.settle({ clientEventId: "later", kind: "committed" });
      expect(shown).toEqual([]);
    });

    it("keeps the message when a later event is refused too", () => {
      using _time = new FakeTime(1_000);
      const { notice, shown } = page();
      notice.show("The page changed");
      notice.made("later", 1_001);
      notice.settle({ clientEventId: "later", kind: "refused" });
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
