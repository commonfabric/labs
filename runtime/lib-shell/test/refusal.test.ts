import { expect } from "@std/expect";
import { FakeTime } from "@std/testing/time";

import { describe, it } from "@commonfabric/test-support/test";

import { RefusalNotice } from "../src/row/refusal.ts";

/** A window that keeps the message it shows. */
function page() {
  const shown: string[] = [];
  const notice = new RefusalNotice({
    show: (text) => void shown.splice(0, 1, text),
    hide: () => void shown.splice(0),
  });
  return { notice, shown };
}

describe("RefusalNotice", () => {
  it("shows the last message", () => {
    const { notice, shown } = page();
    notice.show("Choose a room");
    notice.show("The page changed");
    expect(shown).toEqual(["The page changed"]);
  });

  describe(".settle()", () => {
    it("reports a server fault only for an action that the page still shows", () => {
      const { notice, shown } = page();
      notice.settle({ clientEventId: "discarded", kind: "fault" }, false);
      expect(shown).toEqual([]);
      notice.settle({ clientEventId: "active", kind: "fault" });
      expect(shown).toEqual(["The action failed on the server."]);
    });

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
    notice.hide();
    expect(shown).toEqual([]);
  });
});
