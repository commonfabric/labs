import { expect } from "@std/expect";
import { join } from "@std/path";
import { Identity } from "@commonfabric/identity";
import {
  PatternIndexClient,
  type PatternIndexProgram,
} from "@commonfabric/pattern-index/client";
import {
  completeProgram,
  dataFileSha256,
  WithheldDataFilesError,
} from "@commonfabric/pattern-index/data-files";
import { runtimeProgramFromIndex } from "@commonfabric/pattern-index/deploy";
import { PatternIndexStore } from "@commonfabric/pattern-index/store";
import type { PatternIndexFetch } from "@commonfabric/pattern-index/http-fetch";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

const signer = await Identity.fromPassphrase("pattern-index data files");

const NOTES = '{"people":["a secret name"]}';
const PHOTO = "data:image/png;base64,c2VjcmV0IHBob3Rv";
const GUEST = "<p>the guest</p>";
const SOURCE = 'export default dataFile("./notes.json");\n';

/** A program with an interface file, a data file and a media file. */
const PROGRAM: PatternIndexProgram = {
  main: "/main.tsx",
  files: [
    { name: "/main.tsx", contents: SOURCE },
    { name: "/guest.html", contents: GUEST },
    { name: "/notes.json", contents: NOTES },
    { name: "/photo.png", contents: PHOTO },
  ],
  dataFiles: ["/guest.html", "/notes.json", "/photo.png"],
};

const PUBLISHED = {
  patternId: "pat-1",
  created: true,
  versionId: "ver-1",
  lineageId: "lin-1",
  seq: 1,
};

/** A fetch that records each body it is sent and answers `answer(fn)`. */
const recording = (answer: (fn: string) => unknown) => {
  const sent: { fn: string; body: string }[] = [];
  const fetchFn: PatternIndexFetch = (input, init) => {
    const fn = String(input).split("/").at(-1)!;
    sent.push({ fn, body: typeof init?.body === "string" ? init.body : "" });
    return Promise.resolve(
      new Response(JSON.stringify(answer(fn)), {
        headers: { "Content-Type": "application/json" },
      }),
    );
  };
  return { fetchFn, sent };
};

const publishOf = (program: PatternIndexProgram) => ({
  patternId: "pat-1",
  program,
  description: "people",
  hashtags: [],
});

describe("a private version's data files", () => {
  let dir: string;
  let store: PatternIndexStore;

  beforeEach(async () => {
    dir = await Deno.makeTempDir();
    store = new PatternIndexStore(join(dir, "index.test"));
  });

  afterEach(async () => {
    await Deno.remove(dir, { recursive: true });
  });

  it("are sent as hashes and kept on this machine; code and interface files are sent", async () => {
    const { fetchFn, sent } = recording(() => PUBLISHED);
    const client = new PatternIndexClient({
      baseUrl: "https://index.test/api",
      fetchFn,
      signer,
      dataFileStore: store,
    });

    await client.publishPattern(publishOf(PROGRAM));

    expect(sent.map((call) => call.fn)).toEqual(["publishPattern"]);
    expect(sent[0].body).not.toContain("a secret name");
    expect(sent[0].body).not.toContain("c2VjcmV0IHBob3Rv");
    const body = JSON.parse(sent[0].body);
    expect(body.program.files).toEqual([
      { name: "/main.tsx", contents: SOURCE },
      { name: "/guest.html", contents: GUEST },
      { name: "/notes.json", sha256: dataFileSha256(NOTES) },
      { name: "/photo.png", sha256: dataFileSha256(PHOTO) },
    ]);
    expect(await store.readDataFile(dataFileSha256(NOTES))).toBe(NOTES);
    expect(await store.readDataFile(dataFileSha256(PHOTO))).toBe(PHOTO);
  });

  it("are sent whole when the publisher says the pattern is public by design", async () => {
    const { fetchFn, sent } = recording(() => PUBLISHED);
    const client = new PatternIndexClient({
      baseUrl: "https://index.test/api",
      fetchFn,
      signer,
    });

    await client.publishPattern(publishOf(PROGRAM), { dataFiles: "send" });

    expect(sent[0].body).toContain("a secret name");
  });

  it("are never sent by a client with no store to keep them in: it refuses, sending nothing", async () => {
    const { fetchFn, sent } = recording(() => PUBLISHED);
    const client = new PatternIndexClient({
      baseUrl: "https://index.test/api",
      fetchFn,
      signer,
    });

    await expect(client.publishPattern(publishOf(PROGRAM))).rejects.toThrow(
      "keeps no data files",
    );
    expect(sent).toEqual([]);

    // A program with only code and interface files needs no store.
    await client.publishPattern(publishOf({
      main: "/main.tsx",
      files: [
        { name: "/main.tsx", contents: SOURCE },
        { name: "/guest.html", contents: GUEST },
      ],
      dataFiles: ["/guest.html"],
    }));
    expect(sent.map((call) => call.fn)).toEqual(["publishPattern"]);
  });

  it("are put back from this machine when a version is read, and stay withheld where they are not here", async () => {
    await store.keepDataFile(dataFileSha256(NOTES), NOTES);
    const withheld = {
      ...PROGRAM,
      files: [
        { name: "/main.tsx", contents: SOURCE },
        { name: "/guest.html", contents: GUEST },
        { name: "/notes.json", sha256: dataFileSha256(NOTES) },
        { name: "/photo.png", sha256: dataFileSha256(PHOTO) },
      ],
    };
    const { fetchFn } = recording((fn) =>
      fn === "getVersion"
        ? { versionId: "ver-1", program: withheld }
        : { patternId: "pat-1", program: withheld }
    );
    const client = new PatternIndexClient({
      baseUrl: "https://index.test/api",
      fetchFn,
      signer,
      dataFileStore: store,
    });

    for (
      const read of [
        await client.getVersion({ versionId: "ver-1", includeSource: true }),
        await client.getPattern({ patternId: "pat-1", includeSource: true }),
      ]
    ) {
      expect(read.program?.files).toEqual([
        { name: "/main.tsx", contents: SOURCE },
        { name: "/guest.html", contents: GUEST },
        { name: "/notes.json", contents: NOTES },
        { name: "/photo.png", sha256: dataFileSha256(PHOTO) },
      ]);
      expect(() => completeProgram(read.program!)).toThrow(
        WithheldDataFilesError,
      );
    }
  });

  it("are refused when a read answers a file with neither or both of contents and a hash", async () => {
    for (
      const file of [
        { name: "/notes.json" },
        { name: "/notes.json", contents: NOTES, sha256: dataFileSha256(NOTES) },
      ]
    ) {
      const { fetchFn } = recording(() => ({
        patternId: "pat-1",
        program: { main: "/main.tsx", files: [file] },
      }));
      const client = new PatternIndexClient({
        baseUrl: "https://index.test/api",
        fetchFn,
        signer,
      });
      await expect(client.getPattern({ patternId: "pat-1" })).rejects.toThrow();
    }
  });

  it("are kept only in a private directory of the store, and never read back once changed", async () => {
    const hash = dataFileSha256(NOTES);
    await store.keepDataFile(hash, NOTES);
    const files = join(dir, "index.test", "data-files");
    expect((await Deno.lstat(files)).mode! & 0o777).toBe(0o700);

    await Deno.writeTextFile(join(files, hash), '{"people":[]}');
    await expect(store.readDataFile(hash)).rejects.toThrow(
      "no longer holds the data file",
    );
    await expect(store.keepDataFile(hash, "not these contents")).rejects
      .toThrow("SHA-256 of its contents");

    await Deno.chmod(files, 0o755);
    await expect(store.readDataFile(hash)).rejects.toThrow("only you can read");
    await Deno.chmod(files, 0o700);

    const elsewhere = await Deno.makeTempDir();
    try {
      await Deno.remove(files, { recursive: true });
      await Deno.symlink(elsewhere, files);
      await expect(store.keepDataFile(hash, NOTES)).rejects.toThrow(
        "not a symbolic link",
      );
      expect([...Deno.readDirSync(elsewhere)]).toEqual([]);
    } finally {
      await Deno.remove(elsewhere, { recursive: true });
    }
  });

  it("go to the index with a share, inside the share request", async () => {
    const { fetchFn, sent } = recording(() => ({ changed: true }));
    const client = new PatternIndexClient({
      baseUrl: "https://index.test/api",
      fetchFn,
      signer,
    });

    await client.shareVersion({
      versionId: "ver-1",
      dataFiles: [{ name: "/notes.json", contents: NOTES }],
    });

    expect(sent[0].body).toContain("a secret name");
  });
});

describe("runtimeProgramFromIndex()", () => {
  it("compiles a program read back whole, and refuses one whose data file is not on this machine, naming it", () => {
    expect(runtimeProgramFromIndex(PROGRAM).files.length).toBe(4);
    expect(() =>
      runtimeProgramFromIndex({
        ...PROGRAM,
        files: [
          { name: "/main.tsx", contents: SOURCE },
          { name: "/notes.json", sha256: dataFileSha256(NOTES) },
        ],
      })
    ).toThrow(
      "/notes.json was kept only on the machine that made this version",
    );
  });
});
