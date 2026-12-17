/**
 * Two members of one space on a native server. One member clicks an element
 * that shows a note only that member may read, bound to a handler that asks
 * for the element's text; the other member must not read the note.
 */

import { fromFileUrl, join } from "@std/path";
import { expect } from "@std/expect";

import type { Page } from "playwright-core";

import { describe, it } from "@commonfabric/test-support/test";

import { provision } from "../demo/serve.ts";
import { commitGesture } from "../scripts/browser-transfers.ts";
import { build } from "../scripts/build-browser.ts";
import { decodeSigned } from "../src/trusted/interaction.ts";
import { chrome, root, unitOnly } from "./browser.ts";

const SAFE_PATTERN = `// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

import {
  type Confidential,
  type CurrentPrincipal,
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSpace,
  type PerUser,
  UI,
} from "@commonfabric/pattern-language";

type Private = Confidential<
  Default<string, "">,
  readonly [{
    type: "https://commonfabric.org/cfc/atom/User";
    subject: CurrentPrincipal;
  }]
>;

interface State {
  note: PerUser<Private>;
  shared: PerSpace<Default<string, "">>;
  marks: PerSpace<Default<number, 0>>;
}

type Edit = { detail: { value: string } };

const save = handler<Edit, Pick<State, "note">>(({ detail }, state) => {
  state.note = detail.value;
});

const copy = handler<void, Pick<State, "shared">>(
  (_, state) => {
    state.shared = "clicked";
  },
);

const mark = handler<void, Pick<State, "marks">>((_, state) => {
  state.marks = state.marks + 1;
});

export const Probe = pattern((state: PatternState<State>) => ({
  [UI]: (
    <section>
      <cf-input oncf-submit={save(state)} />
      <cf-card onClick={copy(state)}>{state.note}</cf-card>
      <cf-button onClick={mark(state)}>Mark</cf-button>
      <span className="shared">{state.shared}</span>
      <span className="marks">{state.marks}</span>
    </section>
  ),
}));

export default Probe;
`;

describe("event fields", { ignore: unitOnly }, () => {
  it("rejects element text bindings at compile time and sends no element text between members", async () => {
    await using resources = new AsyncDisposableStack();
    const dir = await Deno.makeTempDir();
    resources.defer(() => Deno.remove(dir, { recursive: true }));
    const rejectedDir = join(dir, "rejected");
    await Deno.mkdir(rejectedDir);
    await expect(
      build(
        fromFileUrl(
          new URL("runtime/row-client/integration/event-fields.tsx", root),
        ),
        rejectedDir,
        "127.0.0.1:0",
      ),
    ).rejects.toThrow("Native pattern compilation failed");

    const safeEntry = join(dir, "safe.tsx");
    await Deno.writeTextFile(safeEntry, SAFE_PATTERN);
    await build(safeEntry, dir, "127.0.0.1:0");
    const { child, ids, signers } = await provision(resources, [{ dir }], dir);
    await chrome(async (ada) => {
      const ben = await ada.context().newPage();
      const origin = child.native;
      const visit = async (page: Page, index: number) => {
        await page.addInitScript(({ origin, value }) => {
          if (location.origin === origin) {
            sessionStorage.setItem("row-fixture", value);
          }
        }, {
          origin,
          value: JSON.stringify({
            seed: (await Deno.readFile(join(dir, "viewer-" + index + ".seed")))
              .toHex(),
            identity: signers.identity,
            space: ids[0],
          }),
        });
        const ready = page.waitForEvent("websocket");
        await page.goto(origin + "/?viewer=" + index);
        await page.locator("cf-input input").waitFor();
        return await ready;
      };
      const socket = await visit(ada, 0);
      await visit(ben, 1);
      const secret = "only-ada-reads-this";
      const input = ada.locator("cf-input input");
      await input.fill(secret);
      await commitGesture(socket, () => input.press("Enter"));
      await ada.locator("cf-card", { hasText: secret }).waitFor();
      expect(await ben.locator("cf-card").textContent()).toBe("");

      let sent = 0;
      const secretBytes = new TextEncoder().encode(secret);
      let leaked = false;
      socket.on("framesent", ({ payload }) => {
        if (typeof payload === "string") return;
        const bytes = new Uint8Array(payload);
        if (bytes[5] === 41 && decodeSigned(bytes).kind === "event") {
          sent++;
          if (new TextDecoder().decode(bytes).includes(secret)) leaked = true;
        }
      });
      await commitGesture(socket, () => ada.locator("cf-card").click());
      await commitGesture(
        socket,
        () => ada.getByRole("button", { name: "Mark" }).click(),
      );
      expect(sent).toBe(2);
      expect(secretBytes.length).toBeGreaterThan(0);
      expect(leaked).toBe(false);

      // A fresh first screen shows what the server releases to Ben.
      await visit(ben, 1);
      expect(await ben.locator("span.marks").textContent()).toBe("1");
      expect(await ben.locator("span.shared").textContent()).toBe("clicked");
    });
  });
});
