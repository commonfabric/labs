/** Checks the read-only guest and denied requests on a disposable lease. */

import { expect } from "@std/expect";
import { webkit } from "../../../runtime/client/integration/browser.ts";
import { openRenderer } from "./session.ts";
import { installChannel } from "./test-channel.ts";

const [flag, directory, address, assets] = Deno.args;
if (flag !== "--disposable" || !directory || !address) {
  throw new Error("Expected --disposable DIR ADDRESS");
}
const { ffi, session, mount } = openRenderer(directory, assets);
try {
  await webkit(async (page) => {
    await installChannel(page);
    const view = await mount(page, address, 2);
    try {
      const title = page.frameLocator("iframe").getByText("Welcome aboard", {
        exact: true,
      });
      expect(await title.textContent({ timeout: 10000 })).toBe(
        "Welcome aboard",
      );
      const [file] = view.files;
      for (
        const invalid of [{ plan: "00".repeat(32) }, { specifier: "main.tsx" }]
      ) {
        expect(view.send({ ...file, ...invalid, id: 77 })).toBe(true);
        expect(await view.next()).toEqual({ kind: "result", id: 77 });
      }
      expect(view.send({ kind: "guest", seq: 1, id: 78, data: "" })).toBe(
        false,
      );
      expect(view.send({ kind: "file", seq: 1, id: 79 })).toBe(false);
      console.log(
        "Read public input and refused foreign plans, unrelated files and guest writes",
      );
    } finally {
      view.close();
    }
  });
} finally {
  ffi.ui_session_close(session);
}
