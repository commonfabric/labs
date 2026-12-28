import { expect } from "@std/expect";

import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import {
  type Access,
  type Binary,
  command,
  end,
  output,
  Server,
  Session,
} from "./cf.ts";

describe("cf", () => {
  let folder: string;
  let access: Access;

  /** Makes a program that takes the place of `cf`. */
  async function program(script: string): Promise<Binary> {
    const path = `${folder}/cf`;
    await Deno.writeTextFile(path, `#!/bin/sh\n${script}\n`);
    await Deno.chmod(path, 0o755);
    return { path, commit: "test" };
  }

  beforeEach(async () => {
    folder = await Deno.makeTempDir();
    access = { folder, server: "ws://127.0.0.1:1" };
  });

  afterEach(() => Deno.remove(folder, { recursive: true }));

  describe("output()", () => {
    it("starts cf with the person's variables and no others", async () => {
      Deno.env.set("CF_DEPLOYMENT", "did:of-the-caller");
      try {
        const printed = await output(await program("env"), [], access);
        const names = printed.trim().split("\n").map((l) => l.split("=")[0]);
        expect(names).not.toContain("CF_DEPLOYMENT");
        expect(printed).toContain(`HOME=${folder}\n`);
        expect(printed).toContain(`CF_KEY_FILE=${folder}/key\n`);
        expect(printed).toContain(`CF_SERVER=ws://127.0.0.1:1\n`);
      } finally {
        Deno.env.delete("CF_DEPLOYMENT");
      }
    });
  });

  describe("command()", () => {
    it("says why cf refused a request", async () => {
      const cf = await program(
        `echo '{"status":"refused","class":"policy","exports":[]}'; exit 4`,
      );
      await expect(command(cf, ["call"], access)).rejects.toThrow(
        /^cf call: exit code 4\n{"status":"refused","class":"policy"}/,
      );
    });
  });

  describe("end()", () => {
    it("accepts a program that has ended already", async () => {
      const { path } = await program("exit 0");
      const child = new Deno.Command(path).spawn();
      await child.status;
      expect(() => child.kill("SIGKILL")).toThrow(TypeError);
      end(child, "SIGKILL");
    });
  });

  describe("Server", () => {
    it("says why cf did not start", async () => {
      const cf = await program(
        `echo '{"message":"Address already in use","status":"error"}'; exit 1`,
      );
      await expect(Server.start(cf, folder, folder)).rejects.toThrow(
        /^cf serve: exit code 1\n{"message":"Address already in use"/,
      );
    });

    it("ends a cf that does not come to listen", async () => {
      const cf = await program(`echo $$ > "${folder}/pid"; exec sleep 600`);
      await expect(Server.start(cf, folder, folder, 1000)).rejects.toThrow(
        "cf serve: did not listen within 1 s",
      );
      const pid = Number(await Deno.readTextFile(`${folder}/pid`));
      expect(() => Deno.kill(pid, "SIGTERM")).toThrow(Deno.errors.NotFound);
    });
  });

  describe("Session", () => {
    /** Prints `replies`, one for each line that it reads. */
    const replying = (...replies: unknown[]) =>
      program([
        ...replies.map((reply) => `read -r _\necho '${JSON.stringify(reply)}'`),
        "cat > /dev/null",
      ].join("\n"));

    const shows = (count: number) => ({
      status: "first",
      edits: [{ op: "place" }, { op: "update", fields: { count } }],
    });

    describe("until()", () => {
      it("returns once a delivery is accepted", async () => {
        const cf = await replying({ id: 1, reply: shows(3) });
        await using session = new Session(cf, access);
        await session.until("cf://a", ([row]) => row.count === 3, 20_000);
      });

      it("fails when no delivery is accepted in time", async () => {
        const cf = await replying({ id: 1, reply: shows(2) });
        await using session = new Session(cf, access);
        await expect(session.until("cf://a", () => false, 1)).rejects.toThrow(
          "gave no result in 0.001 s",
        );
      });
    });

    describe("request()", () => {
      it("fails for a request that was not carried out", async () => {
        const cf = await replying({ id: 1, reply: { status: "not-found" } });
        await using session = new Session(cf, access);
        await expect(session.request({ op: "read", address: "cf://a" }))
          .rejects.toThrow('read cf://a: {"status":"not-found"}');
      });

      it("fails when cf ends before its reply", async () => {
        await using session = new Session(await program("exit 1"), access);
        await expect(session.request({ op: "read", address: "cf://a" }))
          .rejects.toThrow();
      });

      it("gives the reason of a cf that ends during the write", async () => {
        const cf = await program(`echo '{"message":"no key"}'; sleep 0.2`);
        await using session = new Session(cf, access);
        // More than a pipe holds, so that the write ends only with cf.
        const args = "x".repeat(1 << 20);
        await expect(session.request({ op: "call", address: "cf://a", args }))
          .rejects.toThrow('cf session: {"message":"no key"}');
      });
    });
  });
});
