import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { bundle, types } from "../build.ts";

describe("The console build", () => {
  it("reproduces the committed types from the records schemas", async () => {
    const file = new URL("../generated/protocol.ts", import.meta.url);
    expect(await types()).toBe(await Deno.readTextFile(file));
  });

  it("reproduces the JavaScript embedded in the binary", async () => {
    const file = new URL("../generated/console.js", import.meta.url);
    expect(await bundle()).toBe(await Deno.readTextFile(file));
  });

  it("T-RUN-10 imports only the pages and generated protocol", async () => {
    const src = new URL("../src/", import.meta.url);
    const protocol = new URL("../generated/protocol.ts", import.meta.url);
    const result = await new Deno.Command(Deno.execPath(), {
      args: [
        "info",
        "--json",
        "--no-config",
        "--no-npm",
        "--no-remote",
        new URL("page.ts", src).href,
      ],
    }).output();
    expect(result.success).toBe(true);
    const { modules }: { modules: { specifier: string }[] } = JSON.parse(
      new TextDecoder().decode(result.stdout),
    );
    expect(modules.map((m) => m.specifier)).toContain(protocol.href);
    expect(
      modules.filter(({ specifier }) =>
        !specifier.startsWith(src.href) && specifier !== protocol.href
      ),
    ).toEqual([]);
  });
});
