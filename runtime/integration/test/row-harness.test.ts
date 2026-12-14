/** Exercises the opt-in deployment with two real Chrome profiles. */

import { expect } from "@std/expect";

import { Identity } from "@commonfabric/identity";
import { describe, it } from "@commonfabric/test-support/test";

import { FRONTEND_URL, ROW_ENGINE } from "../env.ts";
import { installRowPattern } from "../row-harness.ts";
import { ShellIntegration } from "../shell-utils.ts";
import { createTestSpace } from "../test-space.ts";
import { waitForCondition } from "../utils.ts";

describe("row integration setup", { ignore: !ROW_ENGINE }, () => {
  const owner = new ShellIntegration();
  const guest = new ShellIntegration();
  owner.bindLifecycle();
  guest.bindLifecycle();

  it("installs a Topics root in a space with a second writer", async () => {
    const first = await Identity.generate({ implementation: "noble" });
    const second = await Identity.generate({ implementation: "noble" });
    const spaceDid = await createTestSpace(first, {
      grants: { [second.did()]: "WRITE" },
    });
    const pieceId = await installRowPattern(
      first,
      spaceDid,
      "apps/topics/ui.tsx",
    );
    expect(pieceId).toMatch(/^cfrow1:[a-f0-9]{64}$/);
  });

  it("opens separate Homes, clicks Profile and switches the first browser to the second identity", async () => {
    const first = await Identity.generate({ implementation: "noble" });
    const second = await Identity.generate({ implementation: "noble" });
    const frontendUrl = FRONTEND_URL;
    const home = { builtin: "home" } as const;
    await owner.goto({ frontendUrl, view: home, identity: first });
    await guest.goto({ frontendUrl, view: home, identity: second });
    const page = owner.page();
    await waitForCondition(
      page,
      () => !!document.querySelector("main")?.innerText.includes("My Spaces"),
      { events: ["load"] },
    );
    const button = await page.evaluate(() =>
      Array.from(document.querySelectorAll("main button")).findIndex((el) =>
        el.textContent?.trim() === "Profile"
      )
    );
    expect(button).toBeGreaterThanOrEqual(0);
    const buttons = await page.$$("main button");
    await buttons[button].click();
    await waitForCondition(
      page,
      () =>
        !!document.querySelector("main")?.innerText.includes(
          "No profiles yet.",
        ),
      { events: ["click"] },
    );
    const firstHome = await page.evaluate(() => location.href);
    const secondHome = await guest.page().evaluate(() => location.href);
    expect(secondHome).not.toBe(firstHome);
    await owner.goto({ frontendUrl, view: home, identity: second });
    expect(await page.evaluate(() => location.href)).toBe(secondHome);
  });
});
