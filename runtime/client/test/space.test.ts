import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { spaceIndex, spaceRoutes } from "../demo/space.ts";

describe("development space", () => {
  const entry = { slug: "menu", name: "Tea & <cake>", directory: "build" };

  it("resolves directories relative to the manifest and renders names as text", async () => {
    const routes = spaceRoutes("/space", "cafe", [entry]);
    expect(routes[0].dir).toBe("/space/build");
    const index = spaceIndex("cafe", routes, 3, 2);
    const html = await index.text();
    expect(html).toContain('href="/cafe/menu?viewer=2">Tea &amp; &lt;cake>');
    expect(html).toContain('<option value="2" selected>');
    expect(index.headers.has("set-cookie")).toBe(false);
  });

  it("rejects empty spaces, duplicate paths and ambiguous slugs", () => {
    expect(() => spaceRoutes("/space", "cafe", [])).toThrow();
    expect(() => spaceRoutes("/space", "cafe", [entry, entry])).toThrow();
    for (const slug of ["", "..", "one/two", "a?b", "a#b", "%20", "<a>"]) {
      expect(() => spaceRoutes("/space", slug, [entry])).toThrow();
      expect(() => spaceRoutes("/space", "cafe", [{ ...entry, slug }]))
        .toThrow();
    }
  });
});
