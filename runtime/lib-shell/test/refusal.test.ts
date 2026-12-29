import { expect } from "@std/expect";
import { FakeTime } from "@std/testing/time";

import type { NotKept } from "@commonfabric/client/protocol";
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

    it("says that an action with an unknown answer may have been saved (T-CONN-18)", () => {
      const { notice, shown } = page();
      notice.settle({ clientEventId: "active", kind: "unknown" });
      expect(shown).toEqual([
        "The server’s answer is one that this version of the page does not " +
        "know. The action may or may not have been saved.",
      ]);
    });

    it("leaves the current notice alone when a discarded event lost a value", () => {
      const { notice, shown } = page();
      notice.show("Choose a room");
      notice.settle({
        clientEventId: "discarded",
        kind: "committed",
        notKept: { fields: ["note"], others: false },
      }, false);
      expect(shown).toEqual(["Choose a room"]);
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

    it("keeps a newer notice when an earlier edit lost a value", () => {
      using _time = new FakeTime(1_000);
      const { notice, shown } = page();
      notice.made("earlier", 999);
      notice.show("The page changed");
      const notKept = { fields: ["note"], others: false };
      notice.settle({ clientEventId: "earlier", kind: "committed", notKept });
      expect(shown).toEqual(["The page changed"]);
      notice.settle({ clientEventId: "unknown", kind: "committed", notKept });
      expect(shown[0]).toContain('"note" is not kept');
    });

    it("names the later lost edit in either order of the replies", () => {
      using _time = new FakeTime(1_020);
      for (const later of [1_000, 1_010]) {
        for (const order of [["note", "title"], ["title", "note"]]) {
          const { notice, shown } = page();
          notice.made("note", 1_000);
          notice.made("title", later);
          for (const field of order) {
            notice.settle({
              clientEventId: field,
              kind: "committed",
              notKept: { fields: [field], others: false },
            });
          }
          expect(shown[0]).toContain('"title" is not kept');
        }
      }
    });

    it("orders faults and lost edits by the actions in either reply order", () => {
      using _time = new FakeTime(1_020);
      const fault = { clientEventId: "action", kind: "fault" } as const;
      const lost = {
        clientEventId: "edit",
        kind: "committed",
        notKept: { fields: ["note"], others: false },
      } as const;
      for (const later of [1_000, 1_010]) {
        for (const replies of [[fault, lost], [lost, fault]]) {
          for (const [first, second] of [[fault, lost], [lost, fault]]) {
            const { notice, shown } = page();
            notice.made(first.clientEventId, 1_000);
            notice.made(second.clientEventId, later);
            for (const reply of replies) notice.settle(reply);
            expect(shown[0]).toContain(
              second.kind === "fault"
                ? "failed on the server"
                : '"note" is not kept',
            );
          }
        }
      }
    });

    it("says for each event which of its values are not kept", () => {
      using time = new FakeTime(1_000);
      const { notice, shown } = page();
      const settle = (clientEventId: string, notKept?: NotKept) => {
        time.tick(10);
        notice.made(clientEventId, Date.now());
        notice.settle({
          clientEventId,
          kind: "committed",
          ...(notKept && { notKept }),
        });
      };
      const says = (what: string) =>
        expect(shown).toEqual([
          `${what} not kept. The card you used runs an earlier version of its pattern.`,
        ]);
      const unnamed = "Something you entered or changed here is";
      settle("first", { fields: [], others: true });
      says(unnamed);
      settle("second", { fields: ["note"], others: false });
      says('"note" is');
      settle("kept");
      expect(shown).toEqual([]);
      settle("third", { fields: ["note", "<b>mood</b>"], others: false });
      says('"note" and "<b>mood</b>" are');
      settle("fourth", { fields: ["a", "b"], others: true });
      says('"a", "b" and something else you entered or changed here are');
      settle("fifth", { fields: [], others: true });
      says(unnamed);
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
