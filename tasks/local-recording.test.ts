import { expect } from "@std/expect";
import { fromFileUrl, join } from "@std/path";
import {
  createRunSpool,
  gunzipToText,
  RECORD_SCHEMA_VERSION,
  type ResultLine,
} from "@commonfabric/test-support/records";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";
import { shipSpool } from "@commonfabric/ci/records-local";
import { LABS_LOCAL } from "./local-recording.ts";

describe("local-recording", () => {
  let spoolRoot: string;

  beforeEach(async () => {
    spoolRoot = await Deno.makeTempDir({ prefix: "local-recording-" });
  });

  afterEach(async () => {
    await Deno.remove(spoolRoot, { recursive: true });
  });

  it("places the results of a member's test file as that member's unit tests, and no others", async () => {
    // What a lane running the file would record it as, which this
    // repository's topology says; a file it does not hold is not recorded.

    const spool = await createRunSpool(spoolRoot, {
      schema: RECORD_SCHEMA_VERSION,
      line: "context",
      reportId: "01LOCALRECORDING000000000",
      repo: LABS_LOCAL.name,
      commit: "0".repeat(40),
      dirty: false,
      env: "local",
      os: "darwin",
      arch: "aarch64",
      denoVersion: "2.0.0",
      startedAt: "2026-12-11T00:00:00.000Z",
    });
    const lines: ResultLine[] = [
      "base/text/test/utf8.test.ts",
      "base/text/test/no-such.test.ts",
    ].map((file) => ({
      line: "result",
      file,
      name: ["probe"],
      outcome: "pass",
      durationMs: 1,
    }));
    await Deno.writeTextFile(
      join(spool.dir, "results-01LOCALRECORDING00000000.ndjson"),
      lines.map((line) => JSON.stringify(line) + "\n").join(""),
    );
    spool.close();

    const bodies: Uint8Array[] = [];
    const warned: string[] = [];
    const shipped = await shipSpool(spool.dir, {
      key: {
        client_email: "runner@example.com",
        private_key: "",
        token_uri: "https://oauth2.googleapis.com/token",
        cf_username: "runner",
      },
      repository: LABS_LOCAL,
      checkout: fromFileUrl(new URL("..", import.meta.url)),
    }, {
      mintToken: () => Promise.resolve("stub-token"),
      fetchImpl: (_input, init) => {
        if (init?.body instanceof Uint8Array) bodies.push(init.body);
        return Promise.resolve(new Response("{}", { status: 200 }));
      },
      warn: (message) => warned.push(message),
    });

    expect(shipped).toBe(true);
    // The object is the part of the multipart upload after its second
    // blank line, up to the closing boundary.
    const [body = new Uint8Array()] = bodies;
    const ascii = Array.from(body, (byte) => String.fromCharCode(byte)).join(
      "",
    );
    const start = ascii.indexOf("\r\n\r\n", ascii.indexOf("\r\n\r\n") + 4) + 4;
    const records = (await gunzipToText(
      body.slice(start, ascii.lastIndexOf("\r\n--")),
    )).trimEnd().split("\n").slice(1).map((line) => JSON.parse(line).test);
    expect(records).toEqual([{ k: "unit", s: "text", n: "probe" }]);
    expect(warned).toEqual([
      "the results of base/text/test/no-such.test.ts are not recorded: " +
      "suites record them as nothing",
    ]);
  });
});
