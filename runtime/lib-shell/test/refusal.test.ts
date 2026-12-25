import { expect } from "@std/expect";
import { FakeTime } from "@std/testing/time";

import { describe, it } from "@commonfabric/test-support/test";

import { LimitNotice, RefusalNotice } from "../src/row/refusal.ts";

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
