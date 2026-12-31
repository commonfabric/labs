import { expect } from "@std/expect";

import type { EndSession } from "@commonfabric/client/protocol";
import { describe, it } from "@commonfabric/test-support/test";

import { SigningKey } from "../../client/src/identity/mod.ts";
import { DeviceIdentity, mountAddress } from "../src/row/mod.ts";
import { ServedPage, turns } from "./mounted-view.fixture.ts";

/** The server cannot read a message, which ends the mount. */
const unreadable: EndSession = { kind: "closing", reason: "protocol" };

/** Runs `test` with a mounted page whose button is on the screen. */
async function withMount(
  test: (
    page: ServedPage,
    mount: Awaited<ReturnType<typeof mountAddress>>,
    errors: unknown[],
  ) => Promise<void>,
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
  const errors: unknown[] = [];
  const mount = await mountAddress(page.root, page.address, {
    deployment: page.deployment,
    device,
    assets: page.assets,
    onError: (error) => errors.push(error),
  });
  try {
    await mount.whenSettled();
    await test(page, mount, errors);
  } finally {
    await mount.close();
  }
}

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
