/** Exercises draft isolation and cancellation using the live native client. */
import { expect } from "@std/expect";
import { describe, it } from "@commonfabric/test-support/test";
import { chrome, run, unitOnly } from "../../integration/browser.ts";
import { commitGesture } from "../../scripts/browser-transfers.ts";
import { spaceArguments } from "../../src/protocol/mod.ts";
import { invoke } from "./actions.ts";
import { bindings, install, provision } from "./catalog.ts";
import { contains, mountSurvey } from "./editor.ts";
import { instantiatePlan } from "./instantiate.ts";
import { deployment } from "./server.ts";

async function drafts() {
  const bundle = await run(Deno.execPath(), [
    "bundle",
    "--platform",
    "browser",
    "runtime/client/demo/main.ts",
  ]);
  await deployment(true, async (url, identity, people, _grant, wasm) => {
    const { space, driver, plan } = await provision(
      url,
      identity,
      people[0].key,
      "chat",
      people[1].key.did,
    );
    const participants = people.slice(0, 2).map((p) => p.key.did);
    try {
      const root = await instantiatePlan(
        driver,
        plan.lock.lineage,
        bindings(plan, "Chat", { participants, installers: participants }),
        true,
      );
      if (!root.instance) {
        throw new Error("Root missing " + JSON.stringify(root));
      }
      const create = async (
        file: string,
        type: string,
        values: Record<string, string | string[] | number>,
        refs: Record<string, string> = {},
      ) => {
        const entry = await install(driver, file);
        const fields = bindings(entry, type, values);
        for (const [field, value] of Object.entries(refs)) {
          fields.set(
            entry.lock.exports.active["input:entry#" + type + "." + field],
            { kind: "ref", value },
          );
        }
        const result = await instantiatePlan(
          driver,
          entry.lock.lineage,
          fields,
          false,
        );
        if (!result.instance) {
          throw new Error(file + " " + JSON.stringify(result));
        }
        return result.instance;
      };
      const team = await create("helpers", "Helpers", {
        name: "Volunteers",
        members: participants,
      });
      const installer = await create("installer", "Installer", {}, {
        chat: root.instance,
        team,
      });
      const publisher = await create("publisher", "Publisher", {}, {
        chat: root.instance,
      });
      for (
        const [instance, verb] of [[installer, "install"], [publisher, "cite"]]
      ) {
        const target = await driver.describe(instance);
        expect(
          (await driver.call(
            target.exports.find((e) => e.name === verb)!.id,
            spaceArguments(new Map()),
            { instance, planHash: target.planHash },
          )).kind,
        ).toBe("committed");
      }
      const body = await create("text", "Text", {
        participants,
        summary: "Lunch",
        activity: 42,
      });
      expect(
        (await invoke(driver, root.instance, "post", { instance: body })).kind,
      ).toBe("committed");
      await chrome(async (page) => {
        await using resources = new AsyncDisposableStack();
        const otherSession = async () => {
          const context = await page.context().browser()!.newContext();
          resources.defer(() => context.close());
          return await context.newPage();
        };
        const observers = [await otherSession(), await otherSession()];
        const canary = crypto.randomUUID();
        let disclosed = false;
        const tabs = await Promise.all(
          [page, ...observers].map((tab, i) =>
            mountSurvey(
              tab,
              i === 1 ? people[1] : people[0],
              identity,
              space,
              bundle,
              wasm,
              i === 0 ? undefined : (frame) => {
                disclosed ||= contains(frame, canary);
              },
            )
          ),
        );
        const button = (name: string) =>
          page.getByRole("button", { name, exact: true }).first();
        await Promise.all(
          tabs.map((t) =>
            t.page.getByRole("button", { name: "Offer help", exact: true })
              .waitFor()
          ),
        );
        const click = (name: string) =>
          commitGesture(tabs[0].sockets[0], () => button(name).click());
        for (
          const [picker, label] of [["Offer help", "Offer"], ["Quote", "Words"]]
        ) {
          const words = picker + " " + canary;
          await click(picker);
          const selector = 'cf-input[aria-label="' + label + '"] input';
          const input = page.locator(selector);
          await input.waitFor();
          await input.fill(words);
          expect(await input.inputValue()).toBe(words);
          for (const other of observers) {
            expect(await other.locator(selector).count()).toBe(0);
            expect(await other.getByText("Cancel", { exact: true }).count())
              .toBe(0);
          }
          await click("Cancel");
          await input.waitFor({ state: "detached" });
          await click(picker);
          expect(await input.inputValue()).toBe("");
          await click("Cancel");
          await input.waitFor({ state: "detached" });
        }
        for (const t of tabs) expect(t.errors).toEqual([]);
        expect(disclosed).toBe(false);
      });
    } finally {
      await driver.close();
    }
  });
}
describe("Chat reaction drafts", { ignore: unitOnly }, () => {
  it("isolates Offer and Quote drafts and discards them on cancel", drafts);
});
