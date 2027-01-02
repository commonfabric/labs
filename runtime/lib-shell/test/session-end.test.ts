import { expect } from "@std/expect";

import type { EndSession } from "@commonfabric/client/protocol";
import { describe, it } from "@commonfabric/test-support/test";

import { SigningKey } from "../../client/src/identity/mod.ts";
import { DeviceIdentity, mountAddress } from "../src/row/mod.ts";
import { ServedPage, turns } from "./mounted-view.fixture.ts";

/** The server cannot read a message, which ends the mount. */
const unreadable: EndSession = { kind: "closing", reason: "protocol" };

/**
 * Runs `test` with a mounted page whose button is on the screen. `prepare`
 * runs before the page is mounted.
 */
async function withMount(
  test: (
    page: ServedPage,
    mount: Awaited<ReturnType<typeof mountAddress>>,
    errors: unknown[],
  ) => Promise<void>,
  prepare?: (page: ServedPage) => void,
) {
  const person = new SigningKey();
  using page = new ServedPage(person);
  const device = await DeviceIdentity.link(
    { getItem: () => null, removeItem() {} },
    () => Promise.resolve(person),
    page.identity,
    BigInt(Date.now() + 60_000),
    () => Promise.resolve(),
  );
  prepare?.(page);
  const errors: unknown[] = [];
  const mount = await mountAddress(page.root, page.address, {
    deployment: page.deployment,
    device,
    assets: page.assets,
    onError: (error) => errors.push(error),
  });
  try {
    // A page does not settle while it sends the text of an earlier one.
    if (!prepare) await mount.whenSettled();
    await test(page, mount, errors);
  } finally {
    await mount.close();
  }
}

describe("An embedded page that gets text of an earlier page", () => {
  const key = "cf.row.unsaved.1";
  const typed = (page: ServedPage) => page.keepText("Water the basil");

  it("sends the text and forgets it once the server has it", async () => {
    await withMount(async (page) => {
      await page.received.promise;
      await turns();
      expect(page.events).toEqual(["ee".repeat(16)]);
      expect(sessionStorage.getItem(key)).toBe(null);
      expect(page.text).not.toContain("Water the basil");
    }, (page) => {
      page.confirms = true;
      typed(page);
    });
  });

  it("shows the text when the server refuses it, and does not send it again", async () => {
    await withMount(async (page, mount) => {
      await page.received.promise;
      expect(sessionStorage.getItem(key)).toContain("Water the basil");
      page.refuse();
      await turns();
      expect(page.text).toContain("This text was not saved:Water the basil");
      expect(sessionStorage.getItem(key)).toBe(null);

      page.end(unreadable);
      expect((await mount.ended).unconfirmed).toEqual([]);
    }, typed);
  });

  it("asks the server about the text in the session after a restart", async () => {
    await withMount(async (page, _mount, errors) => {
      await page.received.promise;
      page.end({ kind: "closing", reason: "restart", retryAfterMs: 0 });
      await page.asked.promise;
      expect(sessionStorage.getItem(key)).toContain("Water the basil");

      page.confirm();
      await turns();
      expect(sessionStorage.getItem(key)).toBe(null);
      expect(page.events).toHaveLength(1);
      expect(page.drawn).toBe(true);
      expect(errors).toEqual([]);
    }, typed);
  });

  it("stays open off the page until the server has the text", async () => {
    await withMount(async (page, mount) => {
      await page.received.promise;
      let closed = false;
      const closing = mount.close().then(() => closed = true);
      await turns();
      expect(page.drawn).toBe(false);
      expect(closed).toBe(false);

      page.confirm();
      await closing;
      expect(sessionStorage.getItem(key)).toBe(null);
      expect(page.text).toBe("");
    }, typed);
  });

  it("shows a text on the page that the server refuses after the view has gone", async () => {
    await withMount(async (page, mount) => {
      await page.received.promise;
      const closing = mount.close();
      await turns();
      expect(page.text).toBe("");

      page.refuse();
      await closing;
      expect(page.text).toContain("This text was not saved:Water the basil");
      expect(sessionStorage.getItem(key)).toBe(null);
    }, typed);
  });
});

describe("The end of an embedded page", () => {
  it("names a press that the worker still had when the session ended (CONN-21)", async () => {
    await withMount(async (page, mount, errors) => {
      let ended = false;
      mount.ended.then(() => ended = true);
      page.worker.hold();
      page.press();
      await page.worker.busy.promise;
      page.end(unreadable);
      await turns();
      expect(ended).toBe(false);

      page.worker.release();
      expect(await mount.ended).toMatchObject({
        kind: "ended",
        message: unreadable,
        unconfirmed: [{ clientEventId: "1".padStart(32, "0") }],
      });
      expect(page.events).toEqual([]);
      expect(page.drawn).toBe(false);
      expect(errors).toEqual([]);
    });
  });

  it("does not name a press that the server confirmed", async () => {
    await withMount(async (page, mount) => {
      page.confirms = true;
      page.press();
      await page.received.promise;
      await turns();
      page.end(unreadable);
      expect(await mount.ended).toMatchObject({
        kind: "ended",
        unconfirmed: [],
      });
      expect(page.events).toHaveLength(1);
    });
  });

  it("names a press that the server did not answer", async () => {
    await withMount(async (page, mount) => {
      page.press();
      await page.received.promise;
      page.end(unreadable);
      const { unconfirmed } = await mount.ended;
      expect(unconfirmed.map((action) => action.clientEventId))
        .toEqual(page.events);
      expect(page.events).toHaveLength(1);
    });
  });

  it("does not wait for the worker when the host closes the page meanwhile", async () => {
    await withMount(async (page, mount) => {
      page.worker.hold();
      page.press();
      await page.worker.busy.promise;
      page.end(unreadable);
      await turns();
      await mount.close();
      const { kind, unconfirmed } = await mount.ended;
      expect(kind).toBe("closed");
      expect(unconfirmed).toHaveLength(1);
      expect(unconfirmed[0].clientEventId).toBeUndefined();
    });
  });

  it("names a press that a failed worker had", async () => {
    await withMount(async (page, mount, errors) => {
      page.worker.hold();
      page.press();
      await page.worker.busy.promise;
      page.end(unreadable);
      const failure = new Error("Browser core worker failed");
      page.worker.fail(failure);
      const { kind, unconfirmed } = await mount.ended;
      expect(kind).toBe("ended");
      expect(unconfirmed).toHaveLength(1);
      expect(unconfirmed[0].clientEventId).toBeUndefined();
      expect(errors).toEqual([failure]);
    });
  });
});
