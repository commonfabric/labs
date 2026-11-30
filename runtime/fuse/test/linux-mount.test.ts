/**
 * Mounts a filesystem through the installed libfuse and the kernel, and uses
 * it as a program would, which shows that the structs in `platform-linux.ts`
 * are the ones the installed release reads and writes. It runs only on Linux,
 * and outside continuous integration only where FUSE is available.
 */

import { expect } from "@std/expect";
import { fromFileUrl } from "@std/path";

import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

/** A line of JSON from the daemon: a state it reached, or a value it wrote. */
interface Report {
  state?: string;
  jsonPath?: (string | number)[];
  value?: unknown;
}

/** Whether this machine is one that mounts FUSE filesystems. */
function hasFuse(): boolean {
  return Deno.build.os === "linux" && (
    Deno.env.get("CI") === "true" ||
    new Deno.Command("sh", {
      args: [
        "-c",
        "command -v fusermount3 && test -r /dev/fuse -a -w /dev/fuse",
      ],
    }).outputSync().success
  );
}

describe("linux-mount", { ignore: !hasFuse() }, () => {
  let dir: string;
  let items: string;
  let daemon: Deno.ChildProcess;
  let reader: ReadableStreamDefaultReader<string>;
  let output: string;

  /**
   * Returns the next line of JSON the daemon writes that `matches` accepts.
   * Throws if it stops without writing one.
   */
  async function reported(
    matches: (line: Report) => boolean,
  ): Promise<Report> {
    for (;;) {
      const end = output.indexOf("\n");
      if (end < 0) {
        const { value, done } = await reader.read();
        if (done) throw new Error("the daemon stopped");
        output += value;
        continue;
      }
      const text = output.slice(0, end);
      output = output.slice(end + 1);
      if (!text.startsWith("{")) continue;
      const line: Report = JSON.parse(text);
      if (matches(line)) return line;
    }
  }

  /** The names in directory `path` of the mount, in order. */
  async function names(path: string): Promise<string[]> {
    const entries = await Array.fromAsync(Deno.readDir(path));
    return entries.map((entry) => entry.name).sort();
  }

  beforeEach(async () => {
    dir = await Deno.makeTempDir({ prefix: "fuse-linux-mount-" });
    items = `${dir}/mnt/items`;
    daemon = new Deno.Command(Deno.execPath(), {
      args: [
        "run",
        "--frozen",
        "--allow-all",
        fromFileUrl(new URL("./linux-mount-daemon.ts", import.meta.url)),
        `${dir}/mnt`,
        "--api-url=http://localhost",
        "--cfc-mode=disabled",
        `--supervisor-status=${dir}/status.json`,
      ],
      stdout: "piped",
      stderr: "inherit",
    }).spawn();
    reader = daemon.stdout.pipeThrough(new TextDecoderStream()).getReader();
    output = "";
    await reported(({ state }) => state === "mounted");
  });

  afterEach(async () => {
    try {
      daemon.kill("SIGTERM");
    } catch (error) {
      // The daemon has stopped already where it failed to mount, or where the
      // test stopped it.
      if (!(error instanceof TypeError)) throw error;
    }
    await reader.cancel();
    const { signal } = await daemon.status;
    if (signal !== null) {
      // A daemon that crashed leaves its mount behind.
      await new Deno.Command("fusermount3", {
        args: ["-u", "-z", `${dir}/mnt`],
      })
        .output();
    }
    await Deno.remove(dir, { recursive: true });
  });

  it("lists a directory and describes what it holds", async () => {
    expect(await names(`${dir}/mnt`)).toEqual(["items"]);
    expect(await names(items)).toEqual(["first", "second"]);

    expect((await Deno.stat(items)).isDirectory).toBe(true);
    const file = await Deno.stat(`${items}/first`);
    const { uid } = await Deno.stat(dir);
    expect([file.isFile, file.size, file.nlink, file.uid])
      .toEqual([true, 3, 1, uid]);
    await expect(Deno.stat(`${items}/third`)).rejects.toThrow(
      Deno.errors.NotFound,
    );
  });

  it("tells apart the files that are open for writing at once", async () => {
    const encoder = new TextEncoder();
    const saved: Report[] = [];
    {
      using first = await Deno.open(`${items}/first`, { write: true });
      using second = await Deno.open(`${items}/second`, { write: true });
      await second.write(encoder.encode("TWO"));
      await first.write(encoder.encode("ONE"));
    }
    while (saved.length < 2) {
      saved.push(await reported(({ jsonPath }) => jsonPath !== undefined));
    }

    // Each value is saved when its file is closed, or before that once a while
    // has passed since the write, so the two come in either order.
    expect(new Map(saved.map(({ jsonPath, value }) => [value, jsonPath])))
      .toEqual(
        new Map([
          ["ONE", ["items", "first"]],
          ["TWO", ["items", "second"]],
        ]),
      );
  });

  it("creates a file, and writes what it is given to the cell", async () => {
    await Deno.writeTextFile(`${items}/third`, "three");

    expect(await reported(({ value }) => value === "three")).toEqual({
      jsonPath: ["items", "third"],
      value: "three",
    });
    expect(await Deno.readTextFile(`${items}/third`)).toBe("three");
    expect(await names(items)).toEqual(["first", "second", "third"]);
  });

  it("renames, removes, and makes entries", async () => {
    await Deno.rename(`${items}/first`, `${items}/renamed`);
    await Deno.remove(`${items}/second`);
    await Deno.mkdir(`${items}/made`);

    expect(await names(items)).toEqual(["made", "renamed"]);
    expect(await Deno.readTextFile(`${items}/renamed`)).toBe("one");
  });

  it("leaves an empty directory once unmounted", async () => {
    daemon.kill("SIGTERM");

    expect((await daemon.status).code).toBe(0);
    expect(await names(`${dir}/mnt`)).toEqual([]);
    expect(JSON.parse(await Deno.readTextFile(`${dir}/status.json`)))
      .toMatchObject({ state: "exited", exitCode: 0 });
  });
});
