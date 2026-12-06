/** Tests the patterns route over a directory of files it does not know. */

import { expect } from "@std/expect";
import { join } from "@std/path";
import { Identity } from "@commonfabric/identity";
import { HttpProgramResolver } from "@commonfabric/js-compiler/program";
import { describe, it } from "@commonfabric/test-support/test";
import type { Engine } from "../src/harness/engine.ts";
import { resolveEntryIdentity } from "../src/harness/entry-identity.ts";
import {
  PatternsRoute,
  type PatternsRouteOptions,
} from "../src/harness/patterns-route.deno.ts";
import { PATTERN_KEY_MOVE_COUNT } from "../src/pattern-key-moves.ts";
import { Runtime } from "../src/runtime.ts";
import { StorageManager } from "../src/storage/cache.deno.ts";

const signer = await Identity.fromPassphrase("patterns route");
const ENTRY = "export default 1;\n";
const IMPORTER = 'import "./leaf.ts";\nexport default 2;\n';

// Writes the named files into a fresh temp tree and returns its root. The
// caller removes the tree.
async function tree(files: Record<string, string>): Promise<string> {
  const root = await Deno.makeTempDir({ prefix: "patterns-route-" });
  for (const [path, contents] of Object.entries(files)) {
    const full = join(root, path);
    await Deno.mkdir(join(full, ".."), { recursive: true });
    await Deno.writeTextFile(full, contents);
  }
  return root;
}

// Runs `body` against a route over a temp tree, then removes the tree.
async function withRoute(
  files: Record<string, string>,
  body: (route: PatternsRoute, root: string) => Promise<void>,
  options: PatternsRouteOptions = {},
): Promise<void> {
  const root = await tree(files);
  try {
    await body(new PatternsRoute(root, [], options), root);
  } finally {
    await Deno.remove(root, { recursive: true });
  }
}

function get(path: string, headers: Record<string, string> = {}): Request {
  return new Request(`https://host.invalid${path}`, { headers });
}

describe("PatternsRoute", () => {
  it("includes requested source roots in the identity and cache key", async () => {
    const files = {
      "main.tsx": ENTRY,
      "attached.ts": IMPORTER,
      "leaf.ts": ENTRY,
    };
    await withRoute(files, async (route) => {
      const entry = await route.identity("main.tsx");
      const complete = await route.serve(
        get(
          "/api/patterns/main.tsx?identity&sourceRoot=/api/patterns/attached.ts",
        ),
      );
      const expected = await resolveEntryIdentity(
        "/api/patterns/main.tsx",
        (name) => route.getText(name.slice("/api/patterns/".length)),
        { sourceRoots: ["/api/patterns/attached.ts"] },
      );
      expect(complete?.status).toBe(200);
      expect(await complete?.text()).toBe(expected);
      expect(expected).not.toBe(entry);
      expect(await route.identity("main.tsx")).toBe(entry);
    });
  });

  it("preserves encoded source-root names in the complete identity", async () => {
    await withRoute({
      "main.tsx": ENTRY,
      "foo bar.ts": IMPORTER,
      "leaf.ts": ENTRY,
    }, async (route) => {
      const root = "/api/patterns/foo%20bar.ts";
      const url = new URL(
        "https://host.invalid/api/patterns/main.tsx?identity",
      );
      url.searchParams.append("sourceRoot", root);
      const response = await route.serve(new Request(url));
      const expected = await resolveEntryIdentity(
        "/api/patterns/main.tsx",
        async (name) => {
          const source = await route.serve(get(name));
          expect(source?.status).toBe(200);
          return await source!.text();
        },
        { sourceRoots: [root] },
      );
      expect(response?.status).toBe(200);
      expect(await response?.text()).toBe(expected);
    });
  });

  it("rejects attached roots outside the patterns route", async () => {
    await withRoute({ "main.tsx": ENTRY }, async (route) => {
      for (
        const path of [
          "/etc/passwd",
          "/api/patterns/../secret.ts",
          "file:///secret.ts",
          "/api/patterns/%2e%2e/secret.ts",
          "/api/patterns/..%2fsecret.ts",
          "/api/patterns/%252e%252e/secret.ts",
          "/api/patterns/%5csecret.ts",
          "/api/patterns/%00secret.ts",
          "/api/patterns/%",
        ]
      ) {
        const url = new URL(
          "https://host.invalid/api/patterns/main.tsx?identity",
        );
        url.searchParams.append("sourceRoot", path);
        expect((await route.serve(new Request(url)))?.status).toBe(400);
      }
    });
  });

  it("accepts 32 distinct attached roots", async () => {
    const sourceRoots = Array.from(
      { length: 32 },
      (_, i) => `/api/patterns/root-${i}.ts`,
    );
    const files = {
      "main.tsx": ENTRY,
      "leaf.ts": ENTRY,
      ...Object.fromEntries(sourceRoots.map((name) => [
        name.slice("/api/patterns/".length),
        IMPORTER,
      ])),
    };
    await withRoute(files, async (route) => {
      const url = new URL(
        "https://host.invalid/api/patterns/main.tsx?identity",
      );
      for (const root of sourceRoots) {
        url.searchParams.append("sourceRoot", root);
      }
      const response = await route.serve(new Request(url));
      const expected = await resolveEntryIdentity(
        "/api/patterns/main.tsx",
        (name) => route.getText(name.slice("/api/patterns/".length)),
        { sourceRoots },
      );
      expect(response?.status).toBe(200);
      expect(await response?.text()).toBe(expected);
    });
  });

  it("bounds the number of attached roots an identity request can name", async () => {
    await withRoute({ "main.tsx": ENTRY }, async (route) => {
      const url = new URL(
        "https://host.invalid/api/patterns/main.tsx?identity",
      );
      for (let index = 0; index < 33; index++) {
        url.searchParams.append("sourceRoot", `/api/patterns/root-${index}.ts`);
      }
      expect((await route.serve(new Request(url)))?.status).toBe(400);
    });
  });

  it("serves a file's source under the patterns route", async () => {
    await withRoute({ "system/main.tsx": ENTRY }, async (route) => {
      const response = await route.serve(get("/api/patterns/system/main.tsx"));
      expect(response?.status).toBe(200);
      expect(response?.headers.get("Content-Type")).toContain(
        "text/typescript-jsx",
      );
      expect(await response?.text()).toBe(ENTRY);
    });
  });

  it("serves the entry closure's identity for `?identity`", async () => {
    await withRoute(
      { "main.tsx": IMPORTER, "leaf.ts": ENTRY },
      async (route) => {
        const response = await route.serve(
          get("/api/patterns/main.tsx?identity"),
        );
        expect(response?.status).toBe(200);
        expect(response?.headers.get("Content-Type")).toContain("text/plain");
        const identity = (await response?.text())?.trim();
        expect(identity).toBe(await route.identity("main.tsx"));
      },
    );
  });

  it("serves the identity a worker compiles for a pattern that reads a data file", async () => {
    // The worker stores a data file byte for byte, so the byte order mark that
    // reading the file as source would drop is part of what it hashes.

    const files = {
      "speller.tsx": 'import { dataFile } from "commonfabric";\n' +
        'export default () => dataFile("./words.txt");\n',
      "words.txt": "﻿able\nbaker\n",
    };
    await withRoute(files, async (route) => {
      const storageManager = StorageManager.emulate({ as: signer });
      const runtime = new Runtime({
        apiUrl: new URL("https://host.invalid"),
        storageManager,
      });
      try {
        const program = await runtime.harness.resolve(
          new HttpProgramResolver(
            "https://host.invalid/api/patterns/speller.tsx",
            async (input, init) =>
              await route.serve(new Request(input, init)) ??
                new Response(null, { status: 404 }),
          ),
        );
        expect(program.dataFiles).toEqual(["/api/patterns/words.txt"]);
        const { entryIdentity } = await (runtime.harness as Engine)
          .compileToRecordGraph(program);

        const response = await route.serve(
          get("/api/patterns/speller.tsx?identity"),
        );
        expect(response?.status).toBe(200);
        expect((await response?.text())?.trim()).toBe(entryIdentity);
      } finally {
        await runtime.dispose();
        await storageManager.close();
      }
    });
  });

  it("answers 400 for an identity whose closure reads a data file outside the route", async () => {
    // A rooted `dataFile()` path names a file at the host's root, which this
    // route does not serve. The file named `son` is what a read that dropped
    // the route prefix without checking for it would land on.

    await withRoute(
      {
        "speller.tsx": 'import { dataFile } from "commonfabric";\n' +
          'export default () => dataFile("/data/cities.json");\n',
        "data/cities.json": "[]\n",
        "son": "an unrelated file\n",
      },
      async (route) => {
        const response = await route.serve(
          get("/api/patterns/speller.tsx?identity"),
        );
        expect(response?.status).toBe(400);
        expect((await response?.json()).error).toContain("/data/cities.json");
      },
    );
  });

  it("answers 400 for an identity whose closure reads a file the route refuses to serve", async () => {
    // A worker assembles the program by fetching each file from this route, so
    // a file the route will not serve is one no worker can fetch.

    await withRoute(
      {
        "speller.tsx": 'import { dataFile } from "commonfabric";\n' +
          'export default () => dataFile("./data/cities..json");\n',
        "data/cities..json": "[]\n",
        "importer.tsx": 'import "./lib..x.ts";\nexport default 1;\n',
        "lib..x.ts": ENTRY,
      },
      async (route) => {
        for (const file of ["data/cities..json", "lib..x.ts"]) {
          const response = await route.serve(get(`/api/patterns/${file}`));
          expect(response?.status).toBe(400);
        }
        for (const entry of ["speller.tsx", "importer.tsx"]) {
          const response = await route.serve(
            get(`/api/patterns/${entry}?identity`),
          );
          expect(response?.status).toBe(400);
        }
      },
    );
  });

  it("answers 400 naming the data file for one that is not valid UTF-8", async () => {
    await withRoute(
      {
        "speller.tsx": 'import { dataFile } from "commonfabric";\n' +
          'export default () => dataFile("./words.txt");\n',
      },
      async (route, root) => {
        await Deno.writeFile(
          join(root, "words.txt"),
          new Uint8Array([0x61, 0xff, 0x62]),
        );
        const response = await route.serve(
          get("/api/patterns/speller.tsx?identity"),
        );
        expect(response?.status).toBe(400);
        expect((await response?.json()).error).toContain(
          "/api/patterns/words.txt",
        );
      },
    );
  });

  it("answers 304 when the request already holds the ETag", async () => {
    await withRoute({ "main.tsx": ENTRY }, async (route) => {
      const first = await route.serve(get("/api/patterns/main.tsx"));
      const etag = first!.headers.get("ETag")!;
      const second = await route.serve(
        get("/api/patterns/main.tsx", { "If-None-Match": etag }),
      );
      expect(second?.status).toBe(304);
      expect(await second?.text()).toBe("");
    });
  });

  describe("release time", () => {
    const RELEASED_AT = Date.UTC(2026, 9, 16, 14, 3, 0);

    it("sends the deployment's release time beside an identity", async () => {
      await withRoute({ "main.tsx": ENTRY }, async (route) => {
        const response = await route.serve(
          get("/api/patterns/main.tsx?identity"),
        );
        expect(response?.status).toBe(200);
        expect(response?.headers.get("CF-Released-At")).toBe(
          "2026-10-16T14:03:00.000Z",
        );
        expect(response?.headers.get("Access-Control-Expose-Headers"))
          .toContain("CF-Released-At");
        expect((await response?.text())?.trim()).toBe(
          await route.identity("main.tsx"),
        );
      }, { releasedAt: RELEASED_AT });
    });

    it("sends no release time where the deployment states none", async () => {
      await withRoute({ "main.tsx": ENTRY }, async (route) => {
        const response = await route.serve(
          get("/api/patterns/main.tsx?identity"),
        );
        expect(response?.status).toBe(200);
        expect(response?.headers.has("CF-Released-At")).toBe(false);
      });
    });

    it("sends no release time beside a file's source", async () => {
      await withRoute({ "main.tsx": ENTRY }, async (route) => {
        const response = await route.serve(get("/api/patterns/main.tsx"));
        expect(response?.status).toBe(200);
        expect(response?.headers.has("CF-Released-At")).toBe(false);
      }, { releasedAt: RELEASED_AT });
    });

    it("returns a 304 carrying the release time for an identity revalidated in the same release", async () => {
      await withRoute({ "main.tsx": ENTRY }, async (route) => {
        const first = await route.serve(get("/api/patterns/main.tsx?identity"));
        const second = await route.serve(
          get("/api/patterns/main.tsx?identity", {
            "If-None-Match": first!.headers.get("ETag")!,
          }),
        );
        expect(second?.status).toBe(304);
        expect(second?.headers.get("CF-Released-At")).toBe(
          "2026-10-16T14:03:00.000Z",
        );
      }, { releasedAt: RELEASED_AT });
    });

    it("returns a 200 for an identity revalidated across a new release of the same source", async () => {
      // The same tree served by two releases: one deploy of a commit, and a
      // later deploy of the same commit, as a rollback is.

      const root = await tree({ "main.tsx": ENTRY });
      try {
        const earlier = new PatternsRoute(root, [], {
          releasedAt: RELEASED_AT,
        });
        const later = new PatternsRoute(root, [], {
          releasedAt: RELEASED_AT + 60_000,
        });
        const first = await earlier.serve(
          get("/api/patterns/main.tsx?identity"),
        );
        const second = await later.serve(
          get("/api/patterns/main.tsx?identity", {
            "If-None-Match": first!.headers.get("ETag")!,
          }),
        );
        expect(second?.status).toBe(200);
        expect(second?.headers.get("CF-Released-At")).toBe(
          "2026-10-16T14:04:00.000Z",
        );
        expect(await second?.text()).toBe(await first?.text());
      } finally {
        await Deno.remove(root, { recursive: true });
      }
    });
  });

  describe("pattern move count", () => {
    it("sends how many moves the table of moved pattern keys records beside an identity, and exposes it", async () => {
      await withRoute({ "main.tsx": ENTRY }, async (route) => {
        const response = await route.serve(
          get("/api/patterns/main.tsx?identity"),
        );
        expect(response?.status).toBe(200);
        expect(response?.headers.get("CF-Pattern-Key-Moves")).toBe(
          String(PATTERN_KEY_MOVE_COUNT),
        );
        expect(response?.headers.get("Access-Control-Expose-Headers"))
          .toContain("CF-Pattern-Key-Moves");
      });
    });
  });

  it("answers 404 for a path that names no file", async () => {
    // The three ways a path fails to name one. Each reports itself
    // differently to the read, and the route serves files, never a listing.

    await withRoute({ "system/main.tsx": ENTRY }, async (route) => {
      for (
        const path of [
          "/api/patterns/absent.tsx",
          "/api/patterns/system",
          "/api/patterns/system/main.tsx/below.ts",
        ]
      ) {
        const response = await route.serve(get(path));
        expect(response?.status).toBe(404);
      }
    });
  });

  it("answers 400 for a path that is not valid percent-encoding", async () => {
    // A stray `%` survives URL parsing and reaches the route as written, so
    // the route is what has to decide about it.

    await withRoute({ "main.tsx": ENTRY }, async (route) => {
      const response = await route.serve(get("/api/patterns/%ZZ.tsx"));
      expect(response?.status).toBe(400);
    });
  });

  it("answers 400 for a path whose decoded name is not valid percent-encoding", async () => {
    // The route decodes the name its router hands it once more, so a `%`
    // the router's decoding produced has to be followed by two hex digits.

    await withRoute({ "main.tsx": ENTRY, "%ZZ.tsx": ENTRY }, async (route) => {
      const served = await route.serve(get("/api/patterns/%25ZZ.tsx"));
      const direct = await route.serveFile("%ZZ.tsx");

      for (const response of [served, direct]) {
        expect(response?.status).toBe(400);
        expect(await response?.json()).toEqual({ error: "Invalid file path" });
      }
      expect((await route.serveFile("main.tsx")).status).toBe(200);
    });
  });

  it("answers 400 naming the file for an identity whose closure imports a path that is not valid percent-encoding", async () => {
    await withRoute(
      {
        "main.tsx": 'import "./%ZZ.ts";\nexport default 1;\n',
        "%ZZ.ts": ENTRY,
      },
      async (route) => {
        const response = await route.serve(
          get("/api/patterns/main.tsx?identity"),
        );

        expect(response?.status).toBe(400);
        expect((await response?.json()).error).toBe(
          "the patterns route does not serve `/api/patterns/%ZZ.ts`",
        );
      },
    );
  });

  it("answers 400 for an entry the light identity path cannot model", async () => {
    // A fabric import folds another pattern's identity into this entry, which
    // only a compile resolves. The entry is answerable, just not this way, and
    // a runtime told `500` would read it as a host to try again later.

    await withRoute(
      { "main.tsx": 'import "cf:some/pattern";' },
      async (route) => {
        const response = await route.serve(
          get("/api/patterns/main.tsx?identity"),
        );
        expect(response?.status).toBe(400);
        expect((await response?.json()).error).toContain("fabric import");
      },
    );
  });

  it("answers 500 for a read failure it does not recognize", async () => {
    // The route names the ways a path fails to name a file and answers 404 for
    // each. Anything else the read reports is this host's own fault until
    // somebody says otherwise, which is the answer that gets looked at.

    await withRoute({ "main.tsx": ENTRY }, async (route) => {
      const response = await route.serve(
        get(`/api/patterns/${"a".repeat(300)}.tsx`),
      );
      expect(response?.status).toBe(500);
    });
  });

  it("answers 400 for a path that would leave the tree", async () => {
    await withRoute({ "main.tsx": ENTRY }, async (route) => {
      for (
        const path of [
          "/api/patterns/..%2Fmain.tsx",
          "/api/patterns/%2Fetc%2Fpasswd",
          "/api/patterns/file:passwd",
        ]
      ) {
        const response = await route.serve(get(path));
        expect(response?.status).toBe(400);
      }
    });
  });

  it("declines a request the route does not address", async () => {
    await withRoute({ "main.tsx": ENTRY }, async (route) => {
      expect(await route.serve(get("/main.tsx"))).toBeUndefined();
      expect(await route.serve(get("/api/patterns/"))).toBeUndefined();
      expect(
        await route.serve(
          new Request("https://host.invalid/api/patterns/main.tsx", {
            method: "POST",
          }),
        ),
      ).toBeUndefined();
    });
  });

  it("answers a HEAD with the headers its GET would carry", async () => {
    // A host probing for a file, or revalidating what it holds, asks with
    // HEAD. It is the validator it comes for, so that has to be the same one
    // the body would have arrived with; the host drops the body itself.

    await withRoute({ "main.tsx": ENTRY }, async (route) => {
      const head = await route.serve(
        new Request("https://host.invalid/api/patterns/main.tsx", {
          method: "HEAD",
        }),
      );
      const body = await route.serve(get("/api/patterns/main.tsx"));
      expect(head?.status).toBe(200);
      expect(head?.headers.get("ETag")).toBe(body?.headers.get("ETag"));
      expect(head?.headers.get("Content-Type")).toBe(
        body?.headers.get("Content-Type"),
      );
    });
  });

  it("refuses a name that resolves outside the directory it serves", async () => {
    // `serve` rejects such a path before this, so the guard here is what a
    // host calling the file accessors directly relies on.

    await withRoute({ "main.tsx": ENTRY }, async (route) => {
      await expect(route.get("../outside.tsx")).rejects.toThrow(
        "Path traversal detected",
      );
    });
  });

  it("serves a directory named for a prefix of its own", async () => {
    const root = await tree({ "main.tsx": ENTRY });
    const extra = await tree({ "main.tsx": IMPORTER, "leaf.ts": ENTRY });
    try {
      const route = new PatternsRoute(root, [
        { routePrefix: "connector/", directory: extra },
      ]);
      expect(await route.getText("connector/main.tsx")).toBe(IMPORTER);
      expect(await route.getText("main.tsx")).toBe(ENTRY);
    } finally {
      await Deno.remove(root, { recursive: true });
      await Deno.remove(extra, { recursive: true });
    }
  });
});
