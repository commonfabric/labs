import { expect } from "@std/expect";
import { decodeBase64, encodeBase64 } from "@std/encoding/base64";
import { decodeBase64Url } from "@std/encoding/base64url";
import { join } from "@std/path";
// deno-lint-ignore no-external-import
import { verify, X509Certificate } from "node:crypto";

import {
  agentConfigReport,
  agentRemovalReport,
  collectCommand,
  defaultDeps,
  defaultGithubTokens,
  type KeyToolDeps,
  main,
  MINT_RUN_TITLE,
  requestCommand,
  runCommand,
  setupCommand,
  uninstallCommand,
  watchForInterrupt,
} from "./test-records-key.ts";
import type { KeyBroker } from "./personal-key.ts";
import { keyIdOf, makeMachineKey } from "./test-records-certificate.ts";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

/** The broker the tool registers through here, which is no real one. */
const BROKER: KeyBroker = {
  repository: "commonfabric/bakery",
  mintWorkflow: "bakery-mint.yml",
  ref: "trunk",
  command: "bake key",
  names: {
    dir: "bakery",
    legacy: {
      dir: "old-bakery",
      deliveryFiles: ["oven-identity.json", "oven-pending-identity.json"],
    },
    file: "oven-key.json",
    accountPrefix: "bakery-gh-",
    accountProject: "bakery-keys",
  },
};

/** The id of the key `DELIVERED` holds. */
const DELIVERED_ID = "d".repeat(40);

/** A key file holding a key made elsewhere, as deliveries brought them. */
const DELIVERED = JSON.stringify({
  client_email: "bakery-gh-octocat@bakery-keys.iam.gserviceaccount.com",
  private_key: (makeMachineKey("octocat")).privateKeyPem,
  private_key_id: DELIVERED_ID,
  token_uri: "https://oauth2.googleapis.com/token",
  cf_username: "octocat",
});

const made = makeMachineKey("octocat");

/** The id of the key `MADE_HERE` holds. */
const MADE_HERE_ID = keyIdOf(made.certificate);

/** A key file holding a key made on this machine, as setup leaves one. */
const MADE_HERE = JSON.stringify({
  ...JSON.parse(DELIVERED),
  private_key: made.privateKeyPem,
  private_key_id: MADE_HERE_ID,
  certificate: encodeBase64(made.certificate),
});

/** The id of a key another of octocat's machines holds. */
const ELSEWHERE_ID = "e".repeat(40);

/** What the minting workflow is dispatched with. */
interface Inputs {
  certificate: string;
  username: string;
  revoke: string;
}

interface WorldOptions {
  /** The ids of the keys Google accepts at the start. */
  keys?: string[];

  /** Who each GitHub token belongs to. */
  login?: string;
  loginStatus?: number;

  /** What GitHub answers a dispatch with; unset, it starts a run. */
  dispatchStatus?: number;

  /**
   * What each run says it is doing, one more of these each time the tool
   * pauses. A run that gets to "success" registers its key.
   */
  runs?: string[];

  /** Pauses between a key's registration and Google accepting it. */
  propagation?: number;

  /** What the token endpoint answers with in place of its judgment. */
  tokenStatus?: number;

  /** What GitHub answers the next search for runs with, in place of runs. */
  listStatus?: number;

  /** How many minutes Google's clock is ahead of this machine's. */
  googleAhead?: number;

  /** How many minutes GitHub's clock is ahead of this machine's. */
  githubAhead?: number;
}

/** Google's and GitHub's side of registering a key. */
interface World {
  /** The ids of the keys Google accepts. */
  keys: Set<string>;

  /** What each dispatch asked for. */
  dispatched: Inputs[];

  /** Does what the minting workflow does with these inputs. */
  mint: (inputs: Inputs) => void;

  /**
   * Starts a minting run with these inputs, as a browser does, which says
   * what `outcome` lists, or what runs say by default.
   */
  start: (inputs: Inputs, outcome?: string[]) => void;

  /** Brings every run to its end, as time passing would. */
  complete: () => void;

  /** Called at each pause of the tool, before anything else moves on. */
  onPause: () => void | Promise<void>;
}

describe("test-records-key", () => {
  let home: string;
  let deps: KeyToolDeps;
  let urls: string[];

  function withFetch(fetchImpl: typeof fetch): void {
    deps = {
      broker: BROKER,
      env: (name) => name === "XDG_CONFIG_HOME" ? home : undefined,
      fetchImpl: ((input: URL | RequestInfo, init?: RequestInit) => {
        urls.push(`${init?.method ?? "GET"} ${String(input)}`);
        return fetchImpl(input, init);
      }) as typeof fetch,
      githubTokens: () =>
        Promise.resolve([{ source: "GH_TOKEN", token: "gh-token" }]),
      pause: () => Promise.resolve(),
    };
  }

  /** Points the tool at a simulated Google and GitHub, and returns it. */
  function withWorld(options: WorldOptions = {}): World {
    const said = options.runs ?? ["queued", "in_progress", "success"];
    const runs: {
      inputs: Inputs;
      step: number;
      said: string[];
      created: string;
    }[] = [];
    const run = (inputs: Inputs, outcome = said) =>
      runs.push({
        inputs,
        step: 0,
        said: outcome,
        created: new Date().toISOString(),
      });
    const propagating: { id: string; pauses: number }[] = [];
    const certified = new Map<string, X509Certificate>();
    let pauses = 0;
    const world: World = {
      keys: new Set(options.keys),
      dispatched: [],
      mint: ({ certificate, revoke }) => {
        const der = decodeBase64(certificate);
        const id = keyIdOf(der);
        if (world.keys.has(id)) return;
        certified.set(id, new X509Certificate(der));
        for (const key of [...world.keys]) {
          if (revoke === "all" || revoke === key) {
            world.keys.delete(key);
          }
        }
        if (options.propagation === undefined) world.keys.add(id);
        else propagating.push({ id, pauses: options.propagation });
      },
      onPause: () => {},
      start: (inputs, outcome) => {
        run(inputs, outcome);
      },
      complete: () => {
        for (const run of runs) {
          if (run.step >= run.said.length - 1) continue;
          run.step = run.said.length - 1;
          if (run.said[run.step] === "success") world.mint(run.inputs);
        }
      },
    };
    const json = (
      value: unknown,
      status = 200,
      ahead = options.githubAhead ?? 0,
    ) =>
      new Response(JSON.stringify(value), {
        status,
        headers: { date: new Date(Date.now() + ahead * 60_000).toUTCString() },
      });
    withFetch(
      ((input: URL | RequestInfo, init?: RequestInit): Promise<Response> => {
        const url = String(input);
        const answer = (): Response => {
          if (url === "https://oauth2.googleapis.com/token") {
            const assertion = new URLSearchParams(String(init?.body))
              .get("assertion")!;
            const [header, claims, signature] = assertion.split(".");
            const { kid } = JSON.parse(atob(header!));
            const certificate = certified.get(kid);
            const signed = certificate === undefined || verify(
              "RSA-SHA256",
              new TextEncoder().encode(`${header}.${claims}`),
              certificate.publicKey,
              decodeBase64Url(signature!),
            );
            const status = options.tokenStatus ??
              (signed && world.keys.has(kid) ? 200 : 400);
            return json(
              status === 200 ? {} : {
                error: "invalid_grant",
                error_description: "No such oven.",
              },
              status,
              options.googleAhead ?? 0,
            );
          }
          if (url.endsWith("/user")) {
            return json(
              { login: options.login ?? "octocat" },
              options.loginStatus,
            );
          }
          if (url.endsWith("/dispatches")) {
            if (options.dispatchStatus !== undefined) {
              return json({}, options.dispatchStatus);
            }
            const { inputs } = JSON.parse(String(init?.body));
            world.dispatched.push(inputs);
            run(inputs);
            return json({ workflow_run_id: runs.length });
          }
          if (url.includes("/workflows/bakery-mint.yml/runs?")) {
            if (options.listStatus !== undefined) {
              const status = options.listStatus;
              delete options.listStatus;
              return json({}, status);
            }
            const created = new URL(url).searchParams.get("created")!;
            expect(created).toMatch(/^>=\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ$/);
            const since = Date.parse(created.slice(2));
            const page = Number(new URL(url).searchParams.get("page"));
            // Another login's runs fill the first page.
            const others = Array.from({ length: 100 }, (_, index) => ({
              id: 1000 + index,
              display_title: `${MINT_RUN_TITLE}someone-else`,
              created: new Date().toISOString(),
            }));
            const listed = [
              ...others,
              ...runs.map(({ inputs, created }, index) => ({
                id: index + 1,
                display_title: `${MINT_RUN_TITLE}${inputs.username}`,
                created,
              })).filter((found) => Date.parse(found.created) >= since)
                .reverse(),
            ];
            return json({
              workflow_runs: listed.slice((page - 1) * 100, page * 100),
            });
          }
          const found = runs[Number(url.match(/\/runs\/(\d+)$/)?.[1]) - 1];
          if (found === undefined) return json({}, 500);
          const doing = found
            .said[Math.min(found.step, found.said.length - 1)]!;
          return json(
            ["queued", "in_progress"].includes(doing)
              ? { status: doing }
              : { status: "completed", conclusion: doing },
          );
        };
        return Promise.resolve(answer());
      }) as typeof fetch,
    );
    deps.pause = async () => {
      if (++pauses > 20) throw new Error("the watch outlasted the simulation");
      await world.onPause();
      for (const waiting of propagating) {
        if (waiting.pauses-- === 0) world.keys.add(waiting.id);
      }
      for (const run of runs) {
        run.step += 1;
        if (run.step < run.said.length && run.said[run.step] === "success") {
          world.mint(run.inputs);
        }
      }
    };
    return world;
  }

  const keyFile = () => join(home, "bakery", "oven-key.json");
  const pendingFile = () => join(home, "bakery", "oven-key.json.pending");

  /** Writes a file of the configuration directory. */
  async function store(path: string, text: string): Promise<void> {
    await Deno.mkdir(join(home, "bakery"), { recursive: true });
    await Deno.writeTextFile(path, text);
  }

  async function read(path: string): Promise<Record<string, string>> {
    return JSON.parse(await Deno.readTextFile(path));
  }

  /** Runs `body`, returning everything it printed. */
  async function printed(body: () => Promise<unknown>): Promise<string> {
    const lines: string[] = [];
    const log = console.log;
    console.log = (line: string) => lines.push(line);
    try {
      await body();
    } finally {
      console.log = log;
    }
    return lines.join("\n");
  }

  /** Expects no file at a path. */
  async function gone(path: string): Promise<void> {
    await expect(Deno.stat(path)).rejects.toThrow(Deno.errors.NotFound);
  }

  beforeEach(async () => {
    home = await Deno.makeTempDir({ prefix: "test-records-key-" });
    urls = [];
  });

  afterEach(async () => {
    await Deno.remove(home, { recursive: true }).catch(() => {});
  });

  describe("setupCommand()", () => {
    it("makes a key, has it registered, and installs it once accepted", async () => {
      const world = withWorld();
      world.onPause = async () => await gone(keyFile());

      await setupCommand(deps);

      const key = await read(keyFile());
      expect([...world.keys]).toEqual([key.private_key_id]);
      expect(key).toMatchObject({
        client_email: "bakery-gh-octocat@bakery-keys.iam.gserviceaccount.com",
        token_uri: "https://oauth2.googleapis.com/token",
        cf_username: "octocat",
      });
      expect(Deno.statSync(keyFile()).mode! & 0o777).toBe(0o600);
      await gone(pendingFile());
    });

    it("sends the workflow the certificate and never the private key", async () => {
      const sent: string[] = [];
      const world = withWorld();
      const inner = deps.fetchImpl;
      deps.fetchImpl = ((input: URL | RequestInfo, init?: RequestInit) => {
        sent.push(String(init?.body ?? ""));
        return inner(input, init);
      }) as typeof fetch;

      await setupCommand(deps);

      const key = await read(keyFile());
      expect(world.dispatched).toEqual([{
        certificate: key.certificate,
        username: "octocat",
        revoke: "none",
      }]);
      const secret = key.private_key!.split("\n")[10]!;
      expect(secret).toHaveLength(64);
      expect(sent.some((body) => body.includes(secret))).toBe(false);
      expect(await Deno.readTextFile(keyFile())).toContain(secret);
    });

    it("dispatches at the broker's ref of the broker's workflow", async () => {
      withWorld();
      const bodies: string[] = [];
      const inner = deps.fetchImpl;
      deps.fetchImpl = ((input: URL | RequestInfo, init?: RequestInit) => {
        if (String(input).endsWith("/dispatches")) {
          bodies.push(String(init?.body));
        }
        return inner(input, init);
      }) as typeof fetch;
      await setupCommand(deps);

      expect(urls).toContain(
        "POST https://api.github.com/repos/commonfabric/bakery/actions/" +
          "workflows/bakery-mint.yml/dispatches",
      );
      expect(JSON.parse(bodies[0]!).ref).toBe("trunk");
    });

    it("names a login that is capitalized in lowercase throughout", async () => {
      const world = withWorld({ login: "OctoCat" });
      await setupCommand(deps);

      expect(world.dispatched[0]!.username).toBe("octocat");
      expect((await read(keyFile())).cf_username).toBe("octocat");
    });

    it("waits for Google to accept a key the run has registered", async () => {
      const world = withWorld({ propagation: 3 });
      const said = await printed(() => setupCommand(deps));

      expect(said).toContain("Minting run succeeded");
      expect(said.match(/Waiting for Google to accept the key/g))
        .toHaveLength(1);
      // Google refusing a key it does not know yet is no news.
      expect(said).not.toContain("No such oven");
      expect(world.keys.has((await read(keyFile())).private_key_id!))
        .toBe(true);
    });

    it("says why Google could not be asked while it waits", async () => {
      const world = withWorld({ propagation: 6 });
      let answers = 0;
      const inner = deps.fetchImpl;
      deps.fetchImpl = (input, init) =>
        String(input) === "https://oauth2.googleapis.com/token" &&
          [3, 4, 5].includes(answers++)
          ? Promise.reject(new TypeError("no route to the oven"))
          : inner(input, init);
      const said = await printed(() => setupCommand(deps));

      // Said once, however many times in a row it could not be asked.
      expect(said.match(/Google could not be asked: no route to the oven/g))
        .toHaveLength(1);
      expect(said).not.toContain("No such oven");
      expect(world.keys.has((await read(keyFile())).private_key_id!))
        .toBe(true);
    });

    it("says each thing the run does once", async () => {
      withWorld({ runs: ["queued", "queued", "in_progress", "success"] });
      const said = await printed(() => setupCommand(deps));

      expect(said.match(/Minting run queued/g)).toHaveLength(1);
      expect(said.match(/Minting run in progress/g)).toHaveLength(1);
    });

    it("installs a key a person registers from the printed values", async () => {
      const world = withWorld({ dispatchStatus: 403 });
      let pauses = 0;
      let said = "";
      const log = console.log;
      console.log = (line: string) => said += `${line}\n`;
      world.onPause = () => {
        if (++pauses !== 2) return;
        const value = (name: string) =>
          said.match(new RegExp(`^ +${name}: (\\S+)$`, "m"))![1]!;
        world.start({
          certificate: value("Certificate"),
          username: value("Username"),
          revoke: value("Revoke"),
        });
      };
      try {
        await setupCommand(deps);
      } finally {
        console.log = log;
      }
      expect(said).toContain(
        "https://github.com/commonfabric/bakery/actions/workflows/" +
          "bakery-mint.yml",
      );
      // Google refusing a key it does not know yet is no news.
      expect(said).not.toContain("No such oven");
      // The run started in the browser is followed like one started here.
      expect(said).toContain(
        "Minting run in progress:\n" +
          "https://github.com/commonfabric/bakery/actions/runs/1",
      );
      expect([...world.keys]).toEqual([
        (await read(keyFile())).private_key_id,
      ]);
    });

    it("reports a run started in a browser failing, and waits for the next", async () => {
      const world = withWorld({ dispatchStatus: 403, listStatus: 503 });
      let pauses = 0;
      world.onPause = async () => {
        const { certificate, revoke } = await read(pendingFile());
        const inputs = {
          certificate: certificate!,
          username: "OctoCat",
          revoke: revoke!,
        };
        pauses += 1;
        // Another login's run is not this one.
        if (pauses === 1) {
          world.start({ ...inputs, username: "hubot" }, ["queued"]);
        }
        if (pauses === 2) world.start(inputs, ["in_progress", "failure"]);
        if (pauses === 4) world.start(inputs);
      };
      const said = await printed(() => setupCommand(deps));

      expect(said).toContain("Listing minting runs failed: HTTP\n503");
      expect(said).toContain(
        "The minting run finished as failure:\n" +
          "https://github.com/commonfabric/bakery/actions/runs/2",
      );
      expect(said).not.toContain("actions/runs/1");
      expect([...world.keys]).toEqual([(await read(keyFile())).private_key_id]);
    });

    it("prints no line longer than it has to", async () => {
      withWorld({ dispatchStatus: 403, listStatus: 503 });
      let said = "";
      const log = console.log;
      console.log = (line: string) => said += `${line}\n`;
      deps.pause = () => Promise.reject(new Error("stopped"));
      try {
        await expect(setupCommand(deps)).rejects.toThrow("stopped");
      } finally {
        console.log = log;
      }
      // A value to copy is indented, and a single word, a path or a URL is
      // not broken.
      for (const line of said.split("\n")) {
        if (line.startsWith(" ") || !line.includes(" ") || line.includes("/")) {
          continue;
        }
        expect(line.length).toBeLessThanOrEqual(72);
      }
    });

    it("fails with the run, keeping the key for another try", async () => {
      for (const conclusion of ["failure", "cancelled"]) {
        withWorld({ runs: ["in_progress", conclusion] });
        await expect(setupCommand(deps)).rejects.toThrow(
          `The minting run finished as ${conclusion}`,
        );
        const waiting = await read(pendingFile());

        const world = withWorld();
        await setupCommand(deps);
        expect((await read(keyFile())).private_key_id).toBe(
          waiting.private_key_id,
        );
        expect([...world.keys]).toEqual([waiting.private_key_id]);
        await Deno.remove(keyFile());
      }
    });

    it("reports a dispatch or a run that GitHub fails", async () => {
      withWorld({ dispatchStatus: 500 });
      await expect(setupCommand(deps)).rejects.toThrow(
        "Dispatching the minting workflow failed: HTTP 500",
      );

      withWorld();
      const inner = deps.fetchImpl;
      deps.fetchImpl =
        ((input: URL | RequestInfo, init?: RequestInit) =>
          String(input).endsWith("/dispatches")
            ? Promise.resolve(new Response("{}"))
            : inner(input, init)) as typeof fetch;
      await expect(setupCommand(deps)).rejects.toThrow(
        "did not say which run it started",
      );

      deps.fetchImpl =
        ((input: URL | RequestInfo, init?: RequestInit) =>
          String(input).endsWith("/dispatches")
            ? Promise.resolve(new Response('{"workflow_run_id":9}'))
            : inner(input, init)) as typeof fetch;
      await expect(setupCommand(deps)).rejects.toThrow(
        "Reading minting run 9 failed: HTTP 500",
      );
    });

    it("names the endpoint it could not reach", async () => {
      withFetch(() => Promise.reject(new TypeError("connection refused")));
      await expect(setupCommand(deps)).rejects.toThrow(
        "Cannot reach https://api.github.com: connection refused",
      );
    });

    it("throws with nowhere to keep the key", async () => {
      withWorld();
      deps.env = () => undefined;
      await expect(setupCommand(deps)).rejects.toThrow(
        "Neither XDG_CONFIG_HOME nor HOME is set.",
      );
    });

    describe("with a key installed", () => {
      /** Installs a key made here, as setup does, into a fresh world. */
      async function installed(options: WorldOptions = {}): Promise<
        { world: World; id: string }
      > {
        withWorld();
        await setupCommand(deps);
        const id = (await read(keyFile())).private_key_id!;
        return {
          world: withWorld({ keys: [id, ELSEWHERE_ID], ...options }),
          id,
        };
      }

      it("leaves a working key made here alone", async () => {
        const { world, id } = await installed();
        const said = await printed(() => setupCommand(deps));

        expect(said).toContain("A reporting key for octocat is installed");
        expect(said).toContain("\n    bake key setup --rotate\n");
        expect(world.dispatched).toEqual([]);
        expect((await read(keyFile())).private_key_id).toBe(id);
      });

      it("leaves a key alone that it could not ask about", async () => {
        const { world } = await installed({ tokenStatus: 503 });
        const said = await printed(() => setupCommand(deps));

        expect(said).toContain("could not be asked just now");
        expect(world.dispatched).toEqual([]);
      });

      it("leaves a key alone when Google cannot be reached", async () => {
        const { world, id } = await installed();
        const inner = deps.fetchImpl;
        deps.fetchImpl = (input, init) =>
          String(input) === "https://oauth2.googleapis.com/token"
            ? Promise.reject(new TypeError("no route to the oven"))
            : inner(input, init);
        const said = await printed(() => setupCommand(deps));

        expect(said).toContain("no route to the oven");
        expect(world.dispatched).toEqual([]);
        expect((await read(keyFile())).private_key_id).toBe(id);
      });

      it("stops at a key file it cannot read", async () => {
        await Deno.mkdir(keyFile(), { recursive: true });
        const world = withWorld();
        await expect(setupCommand(deps)).rejects.toThrow(
          `Cannot read ${keyFile()}`,
        );
        expect(world.dispatched).toEqual([]);
      });

      it("leaves a key made elsewhere alone when it could not ask", async () => {
        await store(keyFile(), DELIVERED);
        const world = withWorld({ keys: [DELIVERED_ID], tokenStatus: 503 });
        const said = await printed(() => setupCommand(deps));

        expect(said).toContain("could not be asked just now: HTTP 503");
        expect(world.dispatched).toEqual([]);
        expect(await Deno.readTextFile(keyFile())).toBe(DELIVERED);
      });

      it("refuses to replace a key of another login", async () => {
        await store(keyFile(), DELIVERED);
        for (
          const flags of [{}, { rotate: true }, { everywhere: true }]
        ) {
          const world = withWorld({ keys: [DELIVERED_ID], login: "hubot" });
          await expect(
            setupCommand(deps, flags),
          ).rejects.toThrow("is for octocat, but this token belongs to hubot");
          expect(world.dispatched).toEqual([]);
        }
        await gone(pendingFile());
        expect(await Deno.readTextFile(keyFile())).toBe(DELIVERED);
      });

      it("replaces a key made elsewhere, revoking it", async () => {
        await store(keyFile(), DELIVERED);
        const world = withWorld({ keys: [DELIVERED_ID, ELSEWHERE_ID] });

        await setupCommand(deps);

        const { private_key_id, certificate } = await read(keyFile());
        expect(certificate).toBeDefined();
        expect(new Set(world.keys)).toEqual(
          new Set([ELSEWHERE_ID, private_key_id]),
        );
      });

      it("replaces a key no longer accepted", async () => {
        const { world, id } = await installed({ keys: [ELSEWHERE_ID] });
        const said = await printed(() => setupCommand(deps));

        expect(said).toContain("is no longer accepted");
        const replacement = (await read(keyFile())).private_key_id!;
        expect(replacement).not.toBe(id);
        expect(new Set(world.keys)).toEqual(
          new Set([ELSEWHERE_ID, replacement]),
        );
      });

      it("replaces a key file that cannot sign", async () => {
        await store(
          keyFile(),
          JSON.stringify({ ...JSON.parse(DELIVERED), private_key: "pem" }),
        );
        const world = withWorld({ keys: [DELIVERED_ID] });

        await setupCommand(deps);
        expect([...world.keys]).toEqual([
          (await read(keyFile())).private_key_id,
        ]);
      });

      it("keeps the new key to its owner when the old one was open", async () => {
        for (const flags of [{ rotate: true }, { everywhere: true }]) {
          await installed();
          await Deno.chmod(keyFile(), 0o644);
          await setupCommand(deps, flags);
          expect(Deno.statSync(keyFile()).mode! & 0o777).toBe(0o600);
        }
      });

      it("stops, replacing nothing, when this machine's clock is wrong", async () => {
        for (
          const [googleAhead, off] of [[90, "90 minutes slow"], [
            -90,
            "90 minutes fast",
          ]] as const
        ) {
          const { world, id } = await installed({
            googleAhead,
            tokenStatus: 400,
          });
          await expect(setupCommand(deps)).rejects.toThrow(
            `This machine's clock is ${off}`,
          );
          expect(world.dispatched).toEqual([]);
          expect((await read(keyFile())).private_key_id).toBe(id);
        }
        const { world } = await installed({ googleAhead: 2 });
        await setupCommand(deps);
        expect(world.dispatched).toEqual([]);
      });

      it("makes no key while this machine's clock is wrong", async () => {
        // The date the key is made on says which keys a rotation
        // everywhere revokes, and Google is not asked anything first.
        for (const githubAhead of [90, -90]) {
          const { world } = await installed({ githubAhead });
          await expect(setupCommand(deps, { everywhere: true })).rejects
            .toThrow("This machine's clock is 90 minutes");
          expect(world.dispatched).toEqual([]);
          await gone(pendingFile());
        }
      });

      it("takes an answer read long after it was sent as it is", async () => {
        const { world } = await installed();
        const inner = deps.fetchImpl;
        const now = Date.now;
        deps.fetchImpl = async (input, init) => {
          const answer = await inner(input, init);
          // The machine slept here.
          Date.now = () => now() + 8 * 60 * 60_000;
          return answer;
        };
        try {
          await setupCommand(deps);
        } finally {
          Date.now = now;
        }
        expect(world.dispatched).toEqual([]);
      });

      it("installs a replacement only once the key it replaces is refused", async () => {
        const { world, id } = await installed();
        world.onPause = () => {
          throw new Error("stopped");
        };
        await expect(setupCommand(deps, { rotate: true })).rejects.toThrow(
          "stopped",
        );
        // The new key is added, and the old one not revoked yet.
        const replacement = (await read(pendingFile())).private_key_id!;
        world.keys.add(replacement);

        await expect(collectCommand(deps)).rejects.toThrow(
          `still accepts the one it replaces, ${id}`,
        );
        expect((await read(keyFile())).private_key_id).toBe(id);

        // Google could not say whether the old key is still accepted.
        const inner = deps.fetchImpl;
        deps.fetchImpl = (input, init) => {
          const assertion = new URLSearchParams(String(init?.body))
            .get("assertion");
          return assertion !== null &&
              JSON.parse(atob(assertion.split(".")[0]!)).kid === id
            ? Promise.reject(new TypeError("no route to the oven"))
            : inner(input, init);
        };
        await expect(collectCommand(deps)).rejects.toThrow(
          `could not be asked about the key it replaces, ${id}`,
        );
        deps.fetchImpl = inner;

        world.keys.delete(id);
        await collectCommand(deps);
        expect((await read(keyFile())).private_key_id).toBe(replacement);
      });

      it("revokes only this machine's key on a rotation", async () => {
        const { world, id } = await installed();
        await setupCommand(deps, { rotate: true });

        const replacement = (await read(keyFile())).private_key_id!;
        expect(world.dispatched.map(({ revoke }) => revoke)).toEqual([id]);
        expect(new Set(world.keys)).toEqual(
          new Set([ELSEWHERE_ID, replacement]),
        );
      });

      it("revokes every other key on a rotation everywhere", async () => {
        const { world } = await installed();
        await setupCommand(deps, { everywhere: true });

        expect([...world.keys]).toEqual([
          (await read(keyFile())).private_key_id,
        ]);
      });

      it("revokes every key when the file does not say which it holds", async () => {
        const { private_key_id: _, ...unnamed } = JSON.parse(DELIVERED);
        await store(keyFile(), JSON.stringify(unnamed));
        const world = withWorld({ keys: [DELIVERED_ID, ELSEWHERE_ID] });

        await setupCommand(deps);
        expect([...world.keys]).toEqual([
          (await read(keyFile())).private_key_id,
        ]);
      });

      it("revokes nothing on a file that holds no key, unless told to", async () => {
        await store(keyFile(), "{ not json");
        for (const rotate of [false, true]) {
          const world = withWorld({ keys: [DELIVERED_ID, ELSEWHERE_ID] });
          await expect(
            setupCommand(deps, { rotate }),
          ).rejects.toThrow(`${keyFile()} holds no reporting key`);
          expect(world.dispatched).toEqual([]);
        }

        const world = withWorld({ keys: [DELIVERED_ID, ELSEWHERE_ID] });
        await setupCommand(deps, { everywhere: true });
        expect([...world.keys]).toEqual([
          (await read(keyFile())).private_key_id,
        ]);
      });
    });

    describe("with a key waiting from an earlier run", () => {
      /** Stops a setup at its first pause, as Ctrl-C would. */
      async function stopped(world: World, rotate = false): Promise<string> {
        world.onPause = () => {
          throw new Error("stopped");
        };
        await expect(
          setupCommand(deps, { rotate }),
        ).rejects.toThrow("stopped");
        return (await read(pendingFile())).private_key_id!;
      }

      it("takes up the same key, whatever the flag", async () => {
        for (const rotate of [false, true]) {
          const id = await stopped(withWorld());
          const world = withWorld();
          await setupCommand(deps, { rotate });
          expect([...world.keys]).toEqual([id]);
          expect((await read(keyFile())).private_key_id).toBe(id);
          await Deno.remove(keyFile());
        }
      });

      it("asks for the revocation first asked for", async () => {
        await store(keyFile(), DELIVERED);
        const id = await stopped(withWorld({ keys: [DELIVERED_ID] }), true);
        const world = withWorld({ keys: [DELIVERED_ID, ELSEWHERE_ID] });

        await setupCommand(deps);
        expect(new Set(world.keys)).toEqual(new Set([ELSEWHERE_ID, id]));
      });

      it("finds the run started in a browser after it stopped watching", async () => {
        await stopped(withWorld({ dispatchStatus: 403 }));
        const { certificate, revoke } = await read(pendingFile());
        const world = withWorld({ dispatchStatus: 403 });
        world.start(
          { certificate: certificate!, username: "octocat", revoke: revoke! },
          ["in_progress", "failure"],
        );
        world.onPause = () => {
          throw new Error("stopped");
        };
        const said = await printed(() =>
          expect(setupCommand(deps)).rejects.toThrow("stopped")
        );
        expect(said).toContain(
          "Minting run in progress:\n" +
            "https://github.com/commonfabric/bakery/actions/runs/1",
        );
      });

      it("names it by its certificate, whatever its file says", async () => {
        const id = await stopped(withWorld());
        const waiting = await read(pendingFile());
        await Deno.writeTextFile(
          pendingFile(),
          JSON.stringify({ ...waiting, private_key_id: "b".repeat(40) }),
        );
        withWorld();

        await setupCommand(deps);
        expect((await read(keyFile())).private_key_id).toBe(id);
      });

      it("installs it at once when its run has succeeded by now", async () => {
        const world = withWorld();
        const id = await stopped(world);
        world.complete();
        world.onPause = () => {
          throw new Error("no wait expected");
        };

        await setupCommand(deps);
        expect((await read(keyFile())).private_key_id).toBe(id);
        expect(world.dispatched).toHaveLength(1);
      });

      it("makes another to revoke everywhere, leaving the first revoked", async () => {
        const id = await stopped(withWorld());
        const world = withWorld({ keys: [id, ELSEWHERE_ID] });

        await setupCommand(deps, { everywhere: true });
        const replacement = (await read(keyFile())).private_key_id!;
        expect(replacement).not.toBe(id);
        expect([...world.keys]).toEqual([replacement]);
        await gone(pendingFile());
      });

      it("takes it up past an installed file that holds no key", async () => {
        const id = await stopped(withWorld());
        await store(keyFile(), "{ not json");
        withWorld();

        await setupCommand(deps);
        expect((await read(keyFile())).private_key_id).toBe(id);
      });

      it("refuses one made for another login", async () => {
        await stopped(withWorld());
        const world = withWorld({ login: "hubot" });

        await expect(setupCommand(deps)).rejects.toThrow(
          "is for octocat, but this token belongs to hubot",
        );
        expect(world.dispatched).toEqual([]);
      });

      it("refuses a file that holds no key made here, and leaves it", async () => {
        await stopped(withWorld());
        const whole = await Deno.readTextFile(pendingFile());
        const { revoke: _, ...unasked } = JSON.parse(whole);
        for (
          const text of [
            "",
            whole.slice(0, 100),
            DELIVERED,
            JSON.stringify(unasked),
            JSON.stringify({ ...unasked, revoke: "some" }),
            JSON.stringify({ ...JSON.parse(whole), certificate: "abc" }),
            // A key that cannot sign would be waited for forever.
            JSON.stringify({ ...JSON.parse(whole), private_key: "pem" }),
          ]
        ) {
          await Deno.writeTextFile(pendingFile(), text);
          const world = withWorld();
          for (
            const command of [setupCommand, requestCommand, collectCommand]
          ) {
            await expect(command(deps)).rejects.toThrow(
              `${pendingFile()} holds no key made here`,
            );
          }
          expect(world.dispatched).toEqual([]);
          expect(await Deno.readTextFile(pendingFile())).toBe(text);
        }
      });
    });
  });

  describe("two commands at once", () => {
    it("installs one key when both watch the same one", async () => {
      const world = withWorld();
      let second: Promise<void> | undefined;
      world.onPause = () => {
        second ??= setupCommand(deps);
      };
      await setupCommand(deps);
      await second;

      expect([...world.keys]).toEqual([(await read(keyFile())).private_key_id]);
      await gone(pendingFile());
    });

    /** Begins a rotation everywhere that stops once its key is made. */
    async function rotateUntilAsked(): Promise<void> {
      await expect(setupCommand({
        ...deps,
        fetchImpl: ((input: URL | RequestInfo, init?: RequestInit) =>
          String(input).endsWith("/dispatches")
            ? Promise.reject(new Error("stopped"))
            : deps.fetchImpl(input, init)) as typeof fetch,
      }, { everywhere: true })).rejects.toThrow("stopped");
    }

    it("installs the key accepted, not one that replaced it meanwhile", async () => {
      // The key is registered in the same pause as the rotation begins.
      const world = withWorld({
        keys: [ELSEWHERE_ID],
        runs: ["queued", "success"],
      });
      let watched: string | undefined;
      world.onPause = async () => {
        watched ??= (await read(pendingFile())).private_key_id;
        world.onPause = () => {};
        await rotateUntilAsked();
      };
      await setupCommand(deps);

      expect((await read(keyFile())).private_key_id).toBe(watched);
      expect(await read(pendingFile())).toMatchObject({ revoke: "all" });
      await setupCommand(deps);
      const rotated = (await read(keyFile())).private_key_id;
      expect(rotated).not.toBe(watched);
      expect([...world.keys]).toEqual([rotated]);
    });

    it("stops waiting for a key that is no longer the one waiting", async () => {
      const world = withWorld();
      world.onPause = rotateUntilAsked;
      await expect(setupCommand(deps)).rejects.toThrow(
        "Another command replaced or removed the key",
      );
      await gone(keyFile());
      expect(await read(pendingFile())).toMatchObject({ revoke: "all" });

      world.onPause = () => uninstallCommand(deps);
      await expect(setupCommand(deps)).rejects.toThrow(
        "Another command replaced or removed the key",
      );
      await gone(pendingFile());
    });

    it("stops the second to make a key, leaving the first's", async () => {
      const world = withWorld();
      // Both commands must see an empty directory. A command that finds a
      // pending key on its first read can legitimately use it again.
      const second: KeyToolDeps = {
        ...deps,
        async writeTextFile(path, text, options) {
          await requestCommand(deps);
          await Deno.writeTextFile(path, text, options);
        },
      };
      await expect(requestCommand(second)).rejects.toThrow(
        "Another command just made a key",
      );
      const pending = await read(pendingFile());
      expect(world.dispatched.map((input) => input.certificate))
        .toEqual([pending.certificate]);
    });
  });

  describe("requestCommand()", () => {
    it("dispatches for a key it leaves waiting", async () => {
      const world = withWorld();
      const said = await printed(() => requestCommand(deps));

      const waiting = await read(pendingFile());
      expect(Deno.statSync(pendingFile()).mode! & 0o777).toBe(0o600);
      expect(world.dispatched.map(({ certificate }) => certificate)).toEqual([
        waiting.certificate,
      ]);
      expect(said).toContain("\n    bake key collect\n");
      await gone(keyFile());
    });

    it("asks for the same key when run again", async () => {
      const world = withWorld();
      await requestCommand(deps);
      await requestCommand(deps);

      expect(world.dispatched).toHaveLength(2);
      expect(world.dispatched[1]).toEqual(world.dispatched[0]);
    });

    it("prints what a person fills in when no token may dispatch", async () => {
      await store(keyFile(), DELIVERED);
      withWorld({ dispatchStatus: 403, keys: [DELIVERED_ID] });
      const said = await printed(() => requestCommand(deps));

      const waiting = await read(pendingFile());
      expect(said).toContain(`    Certificate: ${waiting.certificate}\n`);
      expect(said).toContain("    Username: octocat\n");
      expect(said).toContain(`    Revoke: ${DELIVERED_ID}\n`);
    });

    it("leaves a working key made here alone", async () => {
      withWorld();
      await setupCommand(deps);
      const { private_key_id } = await read(keyFile());
      const world = withWorld({ keys: [private_key_id!] });
      const said = await printed(() => requestCommand(deps));

      expect(said).toContain("A reporting key for octocat is installed");
      expect(world.dispatched).toEqual([]);
      await gone(pendingFile());
    });

    it("throws, making no key, without a usable token", async () => {
      withWorld();
      deps.githubTokens = () => Promise.resolve([]);
      await expect(requestCommand(deps)).rejects.toThrow(
        "No GitHub token was found",
      );
      await gone(pendingFile());
    });
  });

  describe("collectCommand()", () => {
    it("throws with no key waiting", async () => {
      withWorld();
      await expect(collectCommand(deps)).rejects.toThrow(
        `No key is waiting at ${pendingFile()}`,
      );
    });

    it("installs the key once Google accepts it, and not before", async () => {
      const world = withWorld();
      await requestCommand(deps);
      const id = (await read(pendingFile())).private_key_id!;

      await expect(collectCommand(deps)).rejects.toThrow(
        "Google does not accept the key yet.\nRun this command again once " +
          "the minting run has finished",
      );
      await gone(keyFile());

      world.complete();
      await collectCommand(deps);
      expect((await read(keyFile())).private_key_id).toBe(id);
      await gone(pendingFile());
    });

    it("leaves the key waiting when Google cannot be asked", async () => {
      withWorld({ tokenStatus: 503 });
      await requestCommand(deps);
      await expect(collectCommand(deps)).rejects.toThrow(
        "could not be asked: HTTP 503",
      );
      expect((await read(pendingFile())).cf_username).toBe("octocat");
    });

    it("leaves profiles and harness settings as they were", async () => {
      // A profile may be kept read-only or minimal on purpose, and a
      // harness may already carry the variable.
      const world = withWorld();
      const inner = deps.env;
      deps.env = (name) => {
        if (name === "HOME") return home;
        if (name === "SHELL") return "/bin/bash";
        return inner(name);
      };
      const bashrc = join(home, ".bashrc");
      await Deno.writeTextFile(bashrc, "alias l=ls\n");
      await Deno.chmod(bashrc, 0o444);
      const settings = join(home, ".claude", "settings.json");
      await Deno.mkdir(join(home, ".claude"));
      await Deno.writeTextFile(settings, '{"theme":"auto"}');

      await requestCommand(deps);
      world.complete();
      await collectCommand(deps);

      expect(await Deno.readTextFile(bashrc)).toBe("alias l=ls\n");
      await gone(join(home, ".bash_profile"));
      expect(await Deno.readTextFile(settings)).toBe('{"theme":"auto"}');
    });

    describe("what it says about the key test runs use", () => {
      /** What collecting prints, with the variable set to `named`. */
      async function collected(named: string | undefined): Promise<string> {
        const world = withWorld();
        await requestCommand(deps);
        world.complete();
        const inner = deps.env;
        deps.env = (name) =>
          name === "CF_TEST_RECORDS_KEY_FILE" ? named : inner(name);
        return await printed(() => collectCommand(deps));
      }

      it("says test runs report with it when nothing names another", async () => {
        const said = await collected(undefined);
        expect(said).toContain("report with this key");
        expect(said).not.toContain("is set to");
      });

      it("says test runs report with it through the legacy path", async () => {
        const legacy = join(home, "old-bakery", "oven-key.json");
        expect(await collected(legacy)).toContain("report with this key");
      });

      it("says recording is off when the variable is empty", async () => {
        const said = await collected("");
        expect(said).toContain("is empty here, which turns recording off");
        expect(said).not.toContain("Test runs started from here report");
      });

      it("says so when the variable names another key file", async () => {
        const said = await collected("/elsewhere.json");
        expect(said).toContain(
          'CF_TEST_RECORDS_KEY_FILE is set to "/elsewhere.json" here',
        );
        expect(said).not.toContain("Test runs started from here report");
      });
    });
  });

  describe("signing in with several GitHub tokens", () => {
    /** The token each request carried, in order, by what it asked for. */
    let carried: { url: string; token: string | undefined }[];

    /**
     * Answers each request made with `token` as `answer` says, leaving
     * whatever it returns nothing for to the stub.
     */
    function withToken(
      token: string,
      answer: (url: string) => Response | undefined,
    ): void {
      const inner = deps.fetchImpl;
      deps.fetchImpl = ((input: URL | RequestInfo, init?: RequestInit) => {
        const auth = new Headers(init?.headers).get("authorization");
        const answered = auth === `Bearer ${token}`
          ? answer(String(input))
          : undefined;
        return answered !== undefined
          ? Promise.resolve(answered)
          : inner(input, init);
      }) as typeof fetch;
    }

    /** A token GitHub refuses everything to, with this status. */
    function refused(token: string, status: number): void {
      withToken(token, () => new Response("{}", { status }));
    }

    /** Offers these tokens, recording which each request carries. */
    function offering(...tokens: { source: string; token: string }[]): void {
      carried = [];
      deps.githubTokens = () => Promise.resolve(tokens);
      const inner = deps.fetchImpl;
      deps.fetchImpl = ((input: URL | RequestInfo, init?: RequestInit) => {
        const auth = new Headers(init?.headers).get("authorization");
        carried.push({
          url: String(input),
          token: auth?.replace(/^Bearer /, ""),
        });
        return inner(input, init);
      }) as typeof fetch;
    }

    it("registers with the first token GitHub accepts", async () => {
      withWorld();
      refused("stale", 401);
      offering(
        { source: "GH_TOKEN", token: "stale" },
        { source: "`gh auth token`", token: "gh-token" },
      );

      await setupCommand(deps);
      // Only the question of whose it is went out with the refused one.
      expect(
        carried.filter(({ token }) => token === "stale").map(({ url }) => url),
      ).toEqual(["https://api.github.com/user"]);
    });

    it("names each token GitHub refused, and why", async () => {
      withWorld();
      refused("expired", 401);
      refused("limited", 403);
      offering(
        { source: "GH_TOKEN", token: "expired" },
        { source: "`gh auth token`", token: "limited" },
      );

      const failure = setupCommand(deps);
      await expect(failure).rejects.toThrow("GH_TOKEN: HTTP 401");
      await expect(failure).rejects.toThrow("`gh auth token`: HTTP 403");
    });

    it("stops, rather than trying another token, when GitHub fails", async () => {
      // The next token could belong to someone else.
      withWorld();
      refused("unlucky", 502);
      offering(
        { source: "GH_TOKEN", token: "unlucky" },
        { source: "`gh auth token`", token: "gh-token" },
      );

      await expect(setupCommand(deps)).rejects.toThrow(
        "Asking GitHub whose GH_TOKEN is failed: HTTP 502",
      );
      expect(carried.some(({ token }) => token === "gh-token")).toBe(false);
    });

    it("goes on with the tokens it has when a later one fails", async () => {
      withWorld();
      refused("flaky", 502);
      offering(
        { source: "GH_TOKEN", token: "gh-token" },
        { source: "`gh auth token`", token: "flaky" },
      );

      await setupCommand(deps);
    });

    describe("stops at a token that is rate limited rather than refused", () => {
      for (
        const [status, headers] of [
          [403, { "x-ratelimit-remaining": "0" }],
          [429, {}],
        ] as const
      ) {
        it(`with HTTP ${status}`, async () => {
          withWorld();
          withToken(
            "limited",
            () => new Response("{}", { status, headers }),
          );
          offering(
            { source: "GH_TOKEN", token: "limited" },
            { source: "`gh auth token`", token: "gh-token" },
          );

          await expect(setupCommand(deps)).rejects.toThrow(
            `Asking GitHub whose GH_TOKEN is failed: HTTP ${status} ` +
              "(rate limited)",
          );
          expect(carried.some(({ token }) => token === "gh-token")).toBe(
            false,
          );
        });
      }
    });

    it("passes over a token whose owner GitHub does not name", async () => {
      withWorld();
      withToken(
        "nameless",
        (url) => url.endsWith("/user") ? new Response("{}") : undefined,
      );
      offering(
        { source: "GH_TOKEN", token: "nameless" },
        { source: "`gh auth token`", token: "gh-token" },
      );

      await setupCommand(deps);
      expect(
        carried.filter(({ token }) => token === "nameless").map(({ url }) =>
          url
        ),
      ).toEqual(["https://api.github.com/user"]);
    });

    it("leaves out a token of another login", async () => {
      withWorld();
      withToken(
        "theirs",
        (url) =>
          url.endsWith("/user")
            ? new Response(JSON.stringify({ login: "someone-else" }))
            : new Response("{}", { status: 500 }),
      );
      offering(
        { source: "GH_TOKEN", token: "gh-token" },
        { source: "GITHUB_TOKEN", token: "theirs" },
      );

      await setupCommand(deps);
      expect(
        carried.filter(({ token }) => token === "theirs").map(({ url }) => url),
      ).toEqual(["https://api.github.com/user"]);
    });

    it("dispatches with a later token when the first may only read", async () => {
      withWorld();
      withToken(
        "read-only",
        (url) =>
          url.endsWith("/dispatches")
            ? new Response("{}", { status: 403 })
            : undefined,
      );
      // GitHub logins are the same login however they are capitalized.
      withToken(
        "gh-token",
        (url) =>
          url.endsWith("/user")
            ? new Response(JSON.stringify({ login: "OctoCat" }))
            : undefined,
      );
      offering(
        { source: "GH_TOKEN", token: "read-only" },
        { source: "`gh auth token`", token: "gh-token" },
      );

      await setupCommand(deps);
      const dispatches = carried.filter(({ url }) =>
        url.endsWith("/dispatches")
      );
      expect(dispatches.map(({ token }) => token)).toEqual([
        "read-only",
        "gh-token",
      ]);
    });

    it("watches with a later token when the first cannot see the run", async () => {
      withWorld();
      // A token that can name its owner but may not read this repository.
      withToken(
        "unscoped",
        (url) =>
          url.endsWith("/user") ? undefined : new Response("{}", {
            status: 404,
          }),
      );
      offering(
        { source: "GH_TOKEN", token: "unscoped" },
        { source: "`gh auth token`", token: "gh-token" },
      );

      await setupCommand(deps);
      expect(
        carried.filter(({ url }) => url.endsWith("/runs/1")).slice(0, 2)
          .map(({ token }) => token),
      ).toEqual(["unscoped", "gh-token"]);
    });

    it("passes on the last refusal when no token may dispatch", async () => {
      withWorld();
      for (const token of ["unscoped", "also-unscoped"]) {
        withToken(
          token,
          (url) =>
            url.endsWith("/user") ? undefined : new Response("{}", {
              status: token === "unscoped" ? 403 : 404,
            }),
        );
      }
      offering(
        { source: "GH_TOKEN", token: "unscoped" },
        { source: "`gh auth token`", token: "also-unscoped" },
      );

      expect(await printed(() => requestCommand(deps))).toContain(
        "No token here can dispatch the workflow (HTTP 404)",
      );
    });
  });

  describe("an install in the legacy directory", () => {
    const MARKER = "# common-fabric test-records reporting key";
    const legacyLine = 'export CF_TEST_RECORDS_KEY_FILE="$HOME/old-bakery/' +
      'oven-key.json"';
    const sharedLine = 'export CF_TEST_RECORDS_KEY_FILE="$HOME/bakery/' +
      'oven-key.json"';

    /** A workstation set up while the key tool used the legacy directory. */
    async function legacyInstall(): Promise<void> {
      const legacy = join(home, "old-bakery");
      await Deno.mkdir(legacy, { recursive: true });
      await Deno.writeTextFile(
        join(legacy, "oven-identity.json"),
        "{}",
      );
      await Deno.writeTextFile(
        join(legacy, "oven-key.json"),
        MADE_HERE,
        { mode: 0o600 },
      );
      withWorld({ keys: [MADE_HERE_ID, DELIVERED_ID] });
      deps.env = (name) => {
        if (name === "XDG_CONFIG_HOME" || name === "HOME") return home;
        if (name === "SHELL") return "/bin/zsh";
        return undefined;
      };
      await Deno.writeTextFile(
        join(home, ".zshenv"),
        `alias l=ls\n\n${MARKER}\n${legacyLine}\n`,
      );
      await Deno.mkdir(join(home, ".claude"), { recursive: true });
      await Deno.writeTextFile(
        join(home, ".claude", "settings.json"),
        JSON.stringify({
          env: {
            CF_TEST_RECORDS_KEY_FILE: join(legacy, "oven-key.json"),
          },
        }),
      );
    }

    it("moves into the shared directory, exports and all", async () => {
      await legacyInstall();

      await setupCommand(deps);

      const shared = join(home, "bakery");
      expect(
        await Deno.readTextFile(join(shared, "oven-key.json")),
      ).toBe(MADE_HERE);
      expect(
        (await Deno.stat(join(shared, "oven-key.json"))).mode! & 0o777,
      ).toBe(0o600);
      // Nothing is delivered to an identity, so it goes.
      for (
        const name of [
          "oven-identity.json",
          "oven-pending-identity.json",
        ]
      ) {
        await expect(Deno.stat(join(shared, name))).rejects.toThrow(
          Deno.errors.NotFound,
        );
      }
      await expect(Deno.stat(join(home, "old-bakery"))).rejects.toThrow(
        Deno.errors.NotFound,
      );
      expect(await Deno.readTextFile(join(home, ".zshenv"))).toBe(
        `alias l=ls\n\n${MARKER}\n${sharedLine}\n`,
      );
      expect(
        JSON.parse(
          await Deno.readTextFile(join(home, ".claude", "settings.json")),
        ),
      ).toEqual({
        env: {
          CF_TEST_RECORDS_KEY_FILE: join(shared, "oven-key.json"),
        },
      });
      // The key that moved is the one that works; nothing was minted.
      expect(urls.some((line) => line.includes("/dispatches"))).toBe(false);
    });

    it("is taken back by uninstall", async () => {
      await legacyInstall();

      await uninstallCommand(deps);

      expect(await Deno.readTextFile(join(home, ".zshenv"))).toBe(
        "alias l=ls\n",
      );
      expect(
        JSON.parse(
          await Deno.readTextFile(join(home, ".claude", "settings.json")),
        ),
      ).toEqual({});
      await expect(Deno.stat(join(home, "old-bakery"))).rejects.toThrow(
        Deno.errors.NotFound,
      );
      await expect(Deno.stat(join(home, "bakery"))).rejects.toThrow(
        Deno.errors.NotFound,
      );
    });

    it("leaves a file the shared directory already has", async () => {
      await legacyInstall();
      const shared = join(home, "bakery");
      await Deno.mkdir(shared, { recursive: true });
      await Deno.writeTextFile(
        join(shared, "oven-key.json"),
        DELIVERED,
      );

      await requestCommand(deps);

      expect(
        await Deno.readTextFile(join(shared, "oven-key.json")),
      ).toBe(DELIVERED);
      expect(
        await Deno.readTextFile(
          join(home, "old-bakery", "oven-key.json"),
        ),
      ).toBe(MADE_HERE);
      // What the tool exported names the shared key, which setup checks.
      expect(await Deno.readTextFile(join(home, ".zshenv"))).toBe(
        `alias l=ls\n\n${MARKER}\n${sharedLine}\n`,
      );
    });

    it("removes the files that opened deliveries from both directories", async () => {
      await legacyInstall();
      await Deno.mkdir(join(home, "bakery"));
      for (const dir of ["old-bakery", "bakery"]) {
        for (
          const name of ["oven-identity.json", "oven-pending-identity.json"]
        ) {
          await Deno.writeTextFile(join(home, dir, name), "{}");
        }
      }

      await setupCommand(deps);

      await gone(join(home, "old-bakery"));
      const left = [];
      for await (const { name } of Deno.readDir(join(home, "bakery"))) {
        left.push(name);
      }
      expect(left).toEqual(["oven-key.json"]);
    });

    it("takes back keys in both directories on uninstall", async () => {
      await legacyInstall();
      const shared = join(home, "bakery");
      await Deno.mkdir(shared, { recursive: true });
      await Deno.writeTextFile(
        join(shared, "oven-key.json"),
        DELIVERED,
      );

      await uninstallCommand(deps);

      expect(await Deno.readTextFile(join(home, ".zshenv"))).toBe(
        "alias l=ls\n",
      );
      await expect(Deno.stat(join(home, "old-bakery"))).rejects.toThrow(
        Deno.errors.NotFound,
      );
      await expect(Deno.stat(shared)).rejects.toThrow(Deno.errors.NotFound);
    });

    it("finishes a move whose files went but whose exports did not", async () => {
      await legacyInstall();
      const shared = join(home, "bakery");
      await Deno.mkdir(shared, { recursive: true });
      for (
        const name of ["oven-key.json", "oven-identity.json"]
      ) {
        await Deno.rename(
          join(home, "old-bakery", name),
          join(shared, name),
        );
      }
      await Deno.remove(join(home, "old-bakery"));

      await requestCommand(deps);

      expect(await Deno.readTextFile(join(home, ".zshenv"))).toBe(
        `alias l=ls\n\n${MARKER}\n${sharedLine}\n`,
      );
      expect(
        JSON.parse(
          await Deno.readTextFile(join(home, ".claude", "settings.json")),
        ),
      ).toEqual({
        env: {
          CF_TEST_RECORDS_KEY_FILE: join(shared, "oven-key.json"),
        },
      });
    });

    it("moves out of the legacy directory under a plain home", async () => {
      const legacy = join(home, ".config", "old-bakery");
      await Deno.mkdir(legacy, { recursive: true });
      await Deno.writeTextFile(join(legacy, "oven-key.json"), MADE_HERE);
      withWorld({ keys: [MADE_HERE_ID] });
      deps.env = (name) => name === "HOME" ? home : undefined;

      await setupCommand(deps);

      expect(
        await Deno.readTextFile(
          join(home, ".config", "bakery", "oven-key.json"),
        ),
      ).toBe(MADE_HERE);
      await gone(legacy);
    });

    it("finishes a move stopped between the link and the removal", async () => {
      await legacyInstall();
      const shared = join(home, "bakery");
      await Deno.mkdir(shared);
      await Deno.link(
        join(home, "old-bakery", "oven-key.json"),
        join(shared, "oven-key.json"),
      );

      await requestCommand(deps);

      expect(
        await Deno.readTextFile(join(shared, "oven-key.json")),
      ).toBe(MADE_HERE);
      await expect(Deno.stat(join(home, "old-bakery"))).rejects.toThrow(
        Deno.errors.NotFound,
      );
    });

    it("keeps a legacy key a link in the shared directory points at", async () => {
      await legacyInstall();
      const shared = join(home, "bakery");
      const legacyKey = join(home, "old-bakery", "oven-key.json");
      await Deno.mkdir(shared);
      await Deno.symlink(legacyKey, join(shared, "oven-key.json"));

      await requestCommand(deps);

      expect(await Deno.readTextFile(legacyKey)).toBe(MADE_HERE);
      expect(
        await Deno.readTextFile(join(shared, "oven-key.json")),
      ).toBe(MADE_HERE);
    });

    it("reports a move whose old name cannot be removed", async () => {
      await legacyInstall();
      const legacy = join(home, "old-bakery");
      await Deno.chmod(legacy, 0o500);
      try {
        await expect(requestCommand(deps)).rejects.toThrow(
          `Cannot move ${join(legacy, "oven-key.json")}`,
        );
      } finally {
        await Deno.chmod(legacy, 0o700);
      }

      // The next run finds both names on one file and finishes the move.
      await requestCommand(deps);
      await expect(Deno.stat(legacy)).rejects.toThrow(Deno.errors.NotFound);
      expect(
        await Deno.readTextFile(
          join(home, "bakery", "oven-key.json"),
        ),
      ).toBe(MADE_HERE);
    });

    it("stops, leaving the install where it was, when a move fails", async () => {
      await legacyInstall();
      const shared = join(home, "bakery");
      await Deno.mkdir(shared, { mode: 0o500 });
      try {
        await expect(requestCommand(deps)).rejects.toThrow(
          `Cannot move ${join(home, "old-bakery", "oven-key.json")}`,
        );
      } finally {
        await Deno.chmod(shared, 0o700);
      }

      expect(
        await Deno.readTextFile(
          join(home, "old-bakery", "oven-key.json"),
        ),
      ).toBe(MADE_HERE);
      expect(await Deno.readTextFile(join(home, ".zshenv"))).toBe(
        `alias l=ls\n\n${MARKER}\n${legacyLine}\n`,
      );
    });

    it("names a profile it cannot point at the moved key", async () => {
      await legacyInstall();
      // A profile linked into a directory that cannot be written, as a
      // read-only dotfiles checkout is.
      const store = join(home, "store");
      await Deno.mkdir(store);
      await Deno.rename(join(home, ".zshenv"), join(store, "zshenv"));
      await Deno.symlink(join(store, "zshenv"), join(home, ".zshenv"));
      await Deno.chmod(store, 0o500);
      const said: string[] = [];
      const log = console.log;
      console.log = (line: string) => said.push(line);
      try {
        await requestCommand(deps);
      } finally {
        console.log = log;
        await Deno.chmod(store, 0o700);
      }

      expect(said.join("\n")).toContain(
        `${join(home, ".zshenv")} exports CF_TEST_RECORDS_KEY_FILE at the ` +
          "key's old place and cannot be rewritten",
      );
      expect(await Deno.readTextFile(join(store, "zshenv"))).toBe(
        `alias l=ls\n\n${MARKER}\n${legacyLine}\n`,
      );
    });

    it("leaves a workstation with nothing in it alone", async () => {
      withWorld({ keys: [MADE_HERE_ID, DELIVERED_ID] });
      deps.env = (name) => {
        if (name === "XDG_CONFIG_HOME" || name === "HOME") return home;
        if (name === "SHELL") return "/bin/zsh";
        return undefined;
      };

      await requestCommand(deps);

      await expect(Deno.stat(join(home, ".zshenv"))).rejects.toThrow(
        Deno.errors.NotFound,
      );
      await expect(Deno.stat(join(home, "old-bakery"))).rejects.toThrow(
        Deno.errors.NotFound,
      );
    });
  });

  describe("defaultGithubTokens()", () => {
    /** A `gh` that is signed in with `token`, recording how it was asked. */
    function gh(token: string, asked: unknown[] = []) {
      return (
        command: string,
        args: string[],
        env?: Record<string, string>,
      ) => {
        asked.push({ command, args, env });
        return Promise.resolve({
          code: 0,
          stdout: new TextEncoder().encode(`${token}\n`),
        });
      };
    }

    it("returns each variable's token, then the one gh stores", async () => {
      expect(
        await defaultGithubTokens(
          (name) =>
            name === "GH_TOKEN"
              ? "from-gh-token"
              : name === "GITHUB_TOKEN"
              ? "from-github-token"
              : undefined,
          gh("from-gh"),
        ),
      ).toEqual([
        { source: "GH_TOKEN", token: "from-gh-token" },
        { source: "GITHUB_TOKEN", token: "from-github-token" },
        { source: "`gh auth token`", token: "from-gh" },
      ]);
    });

    it("asks gh for github.com's token with the variables emptied", async () => {
      // `gh` answers with a variable's token whenever one is set.
      const asked: unknown[] = [];
      await defaultGithubTokens(() => undefined, gh("from-gh", asked));
      expect(asked).toEqual([{
        command: "gh",
        args: ["auth", "token", "--hostname", "github.com"],
        env: { GH_TOKEN: "", GITHUB_TOKEN: "" },
      }]);
    });

    it("lists a token found twice once", async () => {
      expect(
        await defaultGithubTokens(
          (name) => name === "GH_TOKEN" ? "same" : undefined,
          gh("same"),
        ),
      ).toEqual([{ source: "GH_TOKEN", token: "same" }]);
    });

    it("returns nothing when no source holds one", async () => {
      const empty = () => undefined;
      expect(
        await defaultGithubTokens(
          empty,
          () => Promise.resolve({ code: 1, stdout: new Uint8Array() }),
        ),
      ).toEqual([]);
      expect(await defaultGithubTokens(empty, gh(" "))).toEqual([]);
      expect(
        await defaultGithubTokens(empty, () => Promise.reject(new Error("no"))),
      ).toEqual([]);
      expect(
        await defaultGithubTokens(
          (name) => name === "GH_TOKEN" ? "" : undefined,
          () => Promise.resolve({ code: 1, stdout: new Uint8Array() }),
        ),
      ).toEqual([]);
    });
  });

  describe("defaultDeps()", () => {
    it("returns the wiring the command line runs against", () => {
      const wiring = defaultDeps(BROKER);
      expect(wiring.broker).toBe(BROKER);
      expect(wiring.env).toBe(Deno.env.get);
      expect(wiring.fetchImpl).toBe(fetch);
      expect(typeof wiring.githubTokens).toBe("function");
      expect(typeof wiring.pause).toBe("function");
    });

    it("pauses for one five-second polling interval", async () => {
      const waited: number[] = [];
      const wiring = defaultDeps(BROKER, (ms) => {
        waited.push(ms);
        return Promise.resolve();
      });
      expect(waited).toEqual([]);

      await wiring.pause();
      expect(waited).toEqual([5_000]);
    });
  });

  describe("runCommand()", () => {
    it("returns the exit code and standard output, not standard error", async () => {
      const { code, stdout } = await runCommand(Deno.execPath(), [
        "eval",
        "console.log('out'); console.error('err'); Deno.exit(3)",
      ]);
      expect(code).toBe(3);
      expect(new TextDecoder().decode(stdout)).toBe("out\n");
    });

    it("adds the variables it is given to the command's environment", async () => {
      const read = "console.log(Deno.env.get('CF_RUN_COMMAND_PROBE'))";
      const decode = (bytes: Uint8Array) => new TextDecoder().decode(bytes);
      const given = await runCommand(Deno.execPath(), ["eval", read], {
        CF_RUN_COMMAND_PROBE: "given",
      });
      const plain = await runCommand(Deno.execPath(), ["eval", read]);
      expect(decode(given.stdout)).toBe("given\n");
      expect(decode(plain.stdout)).toBe("undefined\n");
    });
  });

  describe("watchForInterrupt()", () => {
    /** Signals that hold the one listener registered, as the platform would. */
    function heldSignals() {
      const held: { handler?: () => void } = {};
      return {
        held,
        signals: {
          addSignalListener: (_: "SIGINT", handler: () => void) => {
            held.handler = handler;
          },
          removeSignalListener: (_: "SIGINT", handler: () => void) => {
            if (held.handler === handler) delete held.handler;
          },
        },
      };
    }

    it("prints the notice and exits 130 on an interrupt", () => {
      const { held, signals } = heldSignals();
      const exits: number[] = [];
      const printed: string[] = [];
      const log = console.log;
      console.log = (line: string) => printed.push(line);
      try {
        watchForInterrupt("bake key", signals, (code) => {
          exits.push(code);
          throw new Error("exited");
        });
        expect(() => held.handler?.()).toThrow("exited");
      } finally {
        console.log = log;
      }
      // It says how to pick the key up again, in the broker's command.
      expect(printed.length).toBe(1);
      expect(printed[0]).toContain("\n    bake key setup\n");
      expect(printed[0]).not.toContain("deno task");
      expect(exits).toEqual([130]);
    });

    it("returns the call that takes its listener back off", () => {
      const { held, signals } = heldSignals();
      const stop = watchForInterrupt("bake key", signals, () => {
        throw new Error("nothing interrupted");
      });
      expect(held.handler).toBeDefined();
      stop();
      expect(held.handler).toBeUndefined();
    });

    it("returns a call that does nothing where the platform delivers no interrupt", () => {
      const stop = watchForInterrupt("bake key", {
        addSignalListener: () => {
          throw new TypeError("unsupported signal");
        },
        removeSignalListener: () => {
          throw new Error("nothing was registered");
        },
      }, () => {
        throw new Error("nothing interrupted");
      });
      expect(() => stop()).not.toThrow();
    });
  });

  describe("uninstallCommand()", () => {
    /**
     * A workstation an earlier version of setup has been through, which
     * exported the key from the profile.
     */
    async function installed(): Promise<string> {
      await store(keyFile(), MADE_HERE);
      withWorld({ keys: [MADE_HERE_ID] });
      const inner = deps.env;
      deps.env = (name) => {
        if (name === "HOME") return home;
        if (name === "SHELL") return "/bin/zsh";
        return inner(name);
      };
      await Deno.writeTextFile(
        join(home, ".zshenv"),
        "alias l=ls\n\n# common-fabric test-records reporting key\n" +
          'export CF_TEST_RECORDS_KEY_FILE="$HOME/bakery/' +
          'oven-key.json"\n',
      );
      return join(home, ".zshenv");
    }

    it("removes the key, one still waiting, and the export", async () => {
      const profile = await installed();
      await requestCommand(deps);

      const said: string[] = [];
      const log = console.log;
      console.log = (line: string) => said.push(line);
      try {
        await uninstallCommand(deps);
      } finally {
        console.log = log;
      }
      expect(said.join("\n")).toContain("Test runs here record nothing.");

      await gone(join(home, "bakery"));
      expect(await Deno.readTextFile(profile)).toBe("alias l=ls\n");
    });

    it("stops an agent harness passing the key file on", async () => {
      await installed();
      const inner = deps.env;
      deps.env = (name) => name === "HOME" ? home : inner(name);
      await Deno.mkdir(join(home, ".claude"), { recursive: true });
      await Deno.writeTextFile(
        join(home, ".claude", "settings.json"),
        JSON.stringify({
          theme: "auto",
          env: {
            CF_TEST_RECORDS_KEY_FILE: join(
              home,
              "bakery",
              "oven-key.json",
            ),
          },
        }),
      );

      await uninstallCommand(deps);

      expect(
        JSON.parse(
          await Deno.readTextFile(join(home, ".claude", "settings.json")),
        ),
      ).toEqual({ theme: "auto" });
    });

    it("keeps a harness pointed at a key this tool did not install", async () => {
      await installed();
      const inner = deps.env;
      deps.env = (name) => name === "HOME" ? home : inner(name);
      await Deno.mkdir(join(home, ".claude"), { recursive: true });
      const text = JSON.stringify({
        env: { CF_TEST_RECORDS_KEY_FILE: "/elsewhere.json" },
      });
      await Deno.writeTextFile(join(home, ".claude", "settings.json"), text);

      await uninstallCommand(deps);
      expect(
        await Deno.readTextFile(join(home, ".claude", "settings.json")),
      ).toBe(text);
    });

    it("reports a harness configuration it cannot read", async () => {
      await installed();
      const inner = deps.env;
      deps.env = (name) => name === "HOME" ? home : inner(name);
      await Deno.mkdir(join(home, ".claude"), { recursive: true });
      await Deno.writeTextFile(
        join(home, ".claude", "settings.json"),
        "{ not json",
      );

      await uninstallCommand(deps);
      expect(
        await Deno.readTextFile(join(home, ".claude", "settings.json")),
      ).toBe("{ not json");
    });

    it("leaves the directory when something else is in it", async () => {
      await installed();
      await Deno.writeTextFile(
        join(home, "bakery", "something-else.json"),
        "{}",
      );

      await uninstallCommand(deps);
      expect(
        await Deno.readTextFile(
          join(home, "bakery", "something-else.json"),
        ),
      ).toBe("{}");
    });

    it("keeps the key when the profile cannot be taken apart", async () => {
      await installed();
      const inner = deps.env;
      deps.env = (name) => name === "HOME" ? home : inner(name);
      // A profile that cannot be read may still name the key, which must
      // then still be there afterwards.
      await Deno.remove(join(home, ".zshenv"));
      await Deno.mkdir(join(home, ".zshenv", "inside"), { recursive: true });

      await expect(uninstallCommand(deps)).rejects.toThrow(
        `${join(home, ".zshenv")} cannot be read or rewritten, so the key`,
      );

      expect(
        (await Deno.stat(join(home, "bakery", "oven-key.json")))
          .isFile,
      ).toBe(true);
    });

    it("says which file it could not remove", async () => {
      withWorld();
      // A directory where the key file goes is not something a delete
      // of the key file can take away.
      await Deno.mkdir(
        join(home, "bakery", "oven-key.json", "inside"),
        { recursive: true },
      );

      await expect(uninstallCommand(deps)).rejects.toThrow("Cannot remove");
    });

    it("says so when there was nothing to remove", async () => {
      withWorld();
      await uninstallCommand(deps);
    });

    it("does not claim recording stopped when a line was kept", async () => {
      await installed();
      const inner = deps.env;
      deps.env = (name) => name === "HOME" ? home : inner(name);
      await Deno.writeTextFile(
        join(home, ".zshenv"),
        `export CF_TEST_RECORDS_KEY_FILE="/elsewhere.json"\n`,
      );
      const said: string[] = [];
      const log = console.log;
      console.log = (line: string) => said.push(line);
      try {
        await uninstallCommand(deps);
      } finally {
        console.log = log;
      }

      const report = said.join("\n");
      expect(report).toContain("What this tool could take back is gone.");
      expect(report).not.toContain("Test runs here record nothing.");
    });

    it("keeps an export the tool did not write", async () => {
      withWorld();
      const inner = deps.env;
      deps.env = (name) => {
        if (name === "HOME") return home;
        if (name === "SHELL") return "/bin/zsh";
        return inner(name);
      };
      const line = `export CF_TEST_RECORDS_KEY_FILE="/elsewhere.json"\n`;
      await Deno.writeTextFile(join(home, ".zshenv"), line);

      await uninstallCommand(deps);
      expect(await Deno.readTextFile(join(home, ".zshenv"))).toBe(line);
    });

    it("leaves spools of records that were never shipped", async () => {
      await installed();
      const spools = join(home, "spools");
      await Deno.mkdir(join(spools, "run-1"), { recursive: true });
      const inner = deps.env;
      deps.env = (name) =>
        name === "CF_TEST_RECORDS_SPOOL_ROOT" ? spools : inner(name);

      await uninstallCommand(deps);
      expect((await Deno.stat(join(spools, "run-1"))).isDirectory).toBe(true);
    });
  });

  describe("agentConfigReport()", () => {
    const update = (outcome: "repointed" | "changed" | "unreadable") => ({
      harness: "Claude Code",
      path: "/h/.claude/settings.json",
      outcome,
    });

    it("says the harness now passes the moved key file on", () => {
      expect(agentConfigReport(update("repointed"), "/k.json")).toContain(
        "Claude Code now passes CF_TEST_RECORDS_KEY_FILE=/k.json",
      );
    });

    it("says nothing was written when the file moved under it", () => {
      expect(agentConfigReport(update("changed"), "/k.json")).toContain(
        "changed while this was writing",
      );
    });

    it("names the file to point at when the configuration does not parse", () => {
      expect(agentConfigReport(update("unreadable"), "/k.json")).toContain(
        "point it at\n/k.json",
      );
    });
  });

  describe("agentRemovalReport()", () => {
    const removal = (
      outcome: "removed" | "kept" | "changed" | "unreadable",
      existing?: string,
    ) => ({
      harness: "Claude Code",
      path: "/h/.claude/settings.json",
      outcome,
      ...(existing !== undefined ? { existing } : {}),
    });

    it("says the harness has stopped carrying the key file", () => {
      expect(agentRemovalReport(removal("removed"))).toContain(
        "no longer passes CF_TEST_RECORDS_KEY_FILE on",
      );
    });

    it("says why a value stayed", () => {
      const report = agentRemovalReport(removal("kept", "/other"));
      expect(report).toContain("/other");
      expect(report).toContain("not the key this tool installed");
    });

    it("says nothing was written when the file moved under it", () => {
      expect(agentRemovalReport(removal("changed"))).toContain(
        "changed while this was writing",
      );
    });

    it("says what to do by hand when the file does not parse", () => {
      expect(agentRemovalReport(removal("unreadable"))).toContain(
        'out of its "env" by hand',
      );
    });
  });

  describe("main()", () => {
    it("returns 2 and prints usage for a command it does not have", async () => {
      withWorld();
      const printed: string[] = [];
      const error = console.error;
      console.error = (line: string) => printed.push(line);
      try {
        expect(await main(["wat"], deps)).toBe(2);
      } finally {
        console.error = error;
      }
      expect(printed).toEqual([
        "usage: bake key <setup [--rotate] [--everywhere]|request|collect|uninstall>",
      ]);
      expect(await main([], deps)).toBe(2);
      // The live dependencies refuse it the same way.
      expect(await main(["wat"], defaultDeps(BROKER))).toBe(2);
    });

    it("returns 2 for an argument the command does not take", async () => {
      withWorld();
      expect(await main(["setup", "--wat"], deps)).toBe(2);
      expect(await main(["request", "--wat"], deps)).toBe(2);
      expect(await main(["collect", "--wat"], deps)).toBe(2);
      expect(await main(["uninstall", "--wat"], deps)).toBe(2);
    });

    it("runs uninstall", async () => {
      withWorld();
      expect(await main(["uninstall"], deps)).toBe(0);
    });

    it("returns 1 and reports a failure a person can hit", async () => {
      withWorld();
      expect(await main(["collect"], deps)).toBe(1);
    });

    it("installs a key asked for earlier with collect", async () => {
      const world = withWorld();
      expect(await main(["request"], deps)).toBe(0);
      expect(await main(["collect"], deps)).toBe(1);
      world.complete();
      expect(await main(["collect"], deps)).toBe(0);
      expect([...world.keys]).toEqual([(await read(keyFile())).private_key_id]);
    });

    it("passes the flags of setup on", async () => {
      await store(keyFile(), DELIVERED);
      for (
        const [flags, revoke] of [
          [["--everywhere"], "all"],
          // By now the key is one made here, which plain setup would keep.
          [["--rotate"], undefined],
          [["--rotate", "--everywhere"], "all"],
        ] as const
      ) {
        const { private_key_id } = await read(keyFile());
        const world = withWorld({ keys: [private_key_id!, ELSEWHERE_ID] });
        expect(await main(["setup", ...flags], deps)).toBe(0);
        expect(world.dispatched.map((inputs) => inputs.revoke)).toEqual([
          revoke ?? private_key_id,
        ]);
      }
    });

    it("returns 0 for a command that did its work", async () => {
      withWorld();

      expect(await main(["setup"], deps)).toBe(0);
      expect(await main(["request"], deps)).toBe(0);
    });

    it("lets a fault in the tool keep its stack", async () => {
      withWorld();
      deps.githubTokens = () => Promise.reject(new RangeError("bug"));

      await expect(main(["setup"], deps)).rejects.toThrow(RangeError);
    });
  });
});
