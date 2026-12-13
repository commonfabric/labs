import { encodeBase64 } from "@std/encoding/base64";
import { expect } from "@std/expect";
import { fromFileUrl, join } from "@std/path";
import { parse as parseYaml } from "@std/yaml";
import { runDenoCommandWithTemporaryLock } from "@commonfabric/test-support/isolated-deno";

import {
  agentConfigReport,
  agentRemovalReport,
  collectCommand,
  defaultDeps,
  defaultGithubTokens,
  INTERRUPT_NOTICE,
  type KeyToolDeps,
  requestCommand,
  runCli,
  runCommand,
  setupCommand,
  uninstallCommand,
  watchForInterrupt,
} from "./test-records-key.ts";
import {
  generateIdentity,
  type KeyDeliveryIdentity,
  recipientFingerprint,
  seal,
} from "./test-records-crypto.ts";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

/** A key file whose private key can actually sign, as a real one does. */
async function signingKey(): Promise<string> {
  const pair = await crypto.subtle.generateKey(
    {
      name: "RSASSA-PKCS1-v1_5",
      modulusLength: 2048,
      publicExponent: new Uint8Array([1, 0, 1]),
      hash: "SHA-256",
    },
    true,
    ["sign", "verify"],
  ) as CryptoKeyPair;
  const pkcs8 = new Uint8Array(
    await crypto.subtle.exportKey("pkcs8", pair.privateKey),
  );
  const base64 = encodeBase64(pkcs8).replace(
    /(.{64})/g,
    "$1\n",
  );
  return JSON.stringify({
    client_email: "test-records-gh-octocat@p.iam.gserviceaccount.com",
    private_key:
      `-----BEGIN PRIVATE KEY-----\n${base64}\n-----END PRIVATE KEY-----\n`,
    token_uri: "https://oauth2.googleapis.com/token",
    cf_username: "octocat",
  });
}

const KEY_TEXT = await signingKey();
const OTHER_KEY_TEXT = await signingKey();

function u16le(value: number): number[] {
  return [value & 0xff, (value >> 8) & 0xff];
}

function u32le(value: number): number[] {
  return [
    value & 0xff,
    (value >>> 8) & 0xff,
    (value >>> 16) & 0xff,
    (value >>> 24) & 0xff,
  ];
}

// A single-member stored zip, the shape the artifact download serves.
function storedZip(name: string, content: Uint8Array): Uint8Array {
  const nameBytes = new TextEncoder().encode(name);
  const local = [
    0x50,
    0x4b,
    0x03,
    0x04,
    ...u16le(20),
    ...u16le(0),
    ...u16le(0),
    ...u16le(0),
    ...u16le(0),
    ...u32le(0),
    ...u32le(content.length),
    ...u32le(content.length),
    ...u16le(nameBytes.length),
    ...u16le(0),
  ];
  const centralOffset = local.length + nameBytes.length + content.length;
  const central = [
    0x50,
    0x4b,
    0x01,
    0x02,
    ...u16le(20),
    ...u16le(20),
    ...u16le(0),
    ...u16le(0),
    ...u16le(0),
    ...u16le(0),
    ...u32le(0),
    ...u32le(content.length),
    ...u32le(content.length),
    ...u16le(nameBytes.length),
    ...u16le(0),
    ...u16le(0),
    ...u16le(0),
    ...u16le(0),
    ...u32le(0),
    ...u32le(0),
  ];
  const eocd = [
    0x50,
    0x4b,
    0x05,
    0x06,
    ...u16le(0),
    ...u16le(0),
    ...u16le(1),
    ...u16le(1),
    ...u32le(central.length + nameBytes.length),
    ...u32le(centralOffset),
    ...u16le(0),
  ];
  return new Uint8Array([
    ...local,
    ...nameBytes,
    ...content,
    ...central,
    ...nameBytes,
    ...eocd,
  ]);
}

/**
 * A run as the API lists it. `named: false` is a run of a workflow
 * version whose run name does not carry the recipient, which is what the
 * delivery artifact has to identify instead.
 */
function mintRun(
  recipient: string,
  run: {
    id?: number;
    status?: string;
    conclusion?: string;
    created_at?: string;
    named?: boolean;
    actor?: string;
  } = {},
): Record<string, unknown> {
  const id = run.id ?? 42;
  return {
    id,
    status: run.status ?? "completed",
    conclusion: run.conclusion ?? "success",
    created_at: run.created_at ?? "2026-08-21T02:00:00Z",
    html_url: `https://github.com/commonfabric/labs/actions/runs/${id}`,
    display_title: run.named === false
      ? "Test Records Mint"
      : `Mint reporting key for octocat (${recipient})`,
    actor: { login: run.actor ?? "octocat" },
  };
}

interface StubOptions {
  login?: string;
  loginStatus?: number;

  /** What the token endpoint says about the installed key. */
  keyStatus?: number;

  /**
   * One page of runs per listing or run read; the last repeats. A watch
   * that pauses after the last has been served fails rather than waiting
   * on a page that cannot change.
   */
  runPages?: Record<string, unknown>[][];

  runsStatus?: number;

  /** GitHub's clock, as the runs listing reports it. */
  listDate?: string;

  artifacts?: { id: number; name: string; expired?: boolean }[];
  artifactStatus?: number;
  zip?: Uint8Array;
  zipStatus?: number;
  dispatchStatus?: number;
  dispatchDate?: string;

  /** The id of the run an accepted dispatch starts; `mintRun`'s by default. */
  dispatchedRun?: number;
}

describe("test-records-key", () => {
  let home: string;
  let deps: KeyToolDeps;
  let urls: string[];

  function withFetch(fetchImpl: typeof fetch, token = "gh-token"): void {
    deps = {
      env: (name) => name === "XDG_CONFIG_HOME" ? home : undefined,
      fetchImpl: ((input: URL | RequestInfo, init?: RequestInit) => {
        urls.push(`${init?.method ?? "GET"} ${String(input)}`);
        return fetchImpl(input, init);
      }) as typeof fetch,
      githubTokens: () => Promise.resolve([{ source: "GH_TOKEN", token }]),
      pause: () => Promise.resolve(),
    };
  }

  function withStub(options: StubOptions, token = "gh-token"): void {
    let page = 0;
    const pages = options.runPages ?? [[]];
    withFetch(
      ((input: URL | RequestInfo, init?: RequestInit) => {
        const url = String(input);
        if (url.includes("oauth2.googleapis.com/token")) {
          return Promise.resolve(
            new Response(JSON.stringify({ access_token: "t" }), {
              status: options.keyStatus ?? 200,
            }),
          );
        }
        if (url.endsWith("/user")) {
          return Promise.resolve(
            new Response(
              JSON.stringify({ login: options.login ?? "octocat" }),
              { status: options.loginStatus ?? 200 },
            ),
          );
        }
        if (url.endsWith("/dispatches")) {
          const headers = options.dispatchDate !== undefined
            ? { date: options.dispatchDate }
            : undefined;
          // GitHub names the run it started only when asked to.
          const details = options.dispatchStatus === undefined &&
            JSON.parse(String(init?.body)).return_run_details === true;
          const id = options.dispatchedRun ?? 42;
          return Promise.resolve(
            new Response(
              details
                ? JSON.stringify({
                  workflow_run_id: id,
                  run_url: `https://api.github.com/runs/${id}`,
                  html_url: `https://github.com/runs/${id}`,
                })
                : null,
              {
                status: options.dispatchStatus ?? (details ? 200 : 204),
                ...(headers !== undefined ? { headers } : {}),
              },
            ),
          );
        }
        const single = url.match(/\/actions\/runs\/(\d+)$/);
        if (single !== null) {
          const run = pages[Math.min(page++, pages.length - 1)]!
            .find((run) => run.id === Number(single[1]));
          return Promise.resolve(
            run === undefined
              ? new Response("not found", { status: 404 })
              : new Response(JSON.stringify(run), { status: 200 }),
          );
        }
        if (url.includes("/runs?")) {
          const runs = pages[Math.min(page++, pages.length - 1)]!;
          const headers = options.listDate !== undefined
            ? { date: options.listDate }
            : undefined;
          return Promise.resolve(
            new Response(JSON.stringify({ workflow_runs: runs }), {
              status: options.runsStatus ?? 200,
              ...(headers !== undefined ? { headers } : {}),
            }),
          );
        }
        if (url.includes("/artifacts?")) {
          return Promise.resolve(
            new Response(
              JSON.stringify({ artifacts: options.artifacts ?? [] }),
              { status: options.artifactStatus ?? 200 },
            ),
          );
        }
        if (url.endsWith("/zip")) {
          return Promise.resolve(
            new Response(
              (options.zip ?? new Uint8Array()) as unknown as BodyInit,
              { status: options.zipStatus ?? 200 },
            ),
          );
        }
        return Promise.resolve(new Response("unexpected", { status: 500 }));
      }) as typeof fetch,
      token,
    );
    deps.pause = () =>
      page < pages.length
        ? Promise.resolve()
        : Promise.reject(new Error("the watch outlasted the stubbed runs"));
  }

  /**
   * Stores a delivery identity: that of a mint whose key is not installed
   * yet, asked to revoke `revoke`, or with `kept`, one an earlier version
   * kept beside its key.
   */
  async function storeIdentity(
    kept = false,
    revoke = "none",
  ): Promise<KeyDeliveryIdentity> {
    const identity = await generateIdentity();
    await Deno.mkdir(join(home, "commonfabric"), { recursive: true });
    await Deno.writeTextFile(
      join(
        home,
        "commonfabric",
        kept
          ? "test-records-identity.json"
          : "test-records-pending-identity.json",
      ),
      JSON.stringify(kept ? identity : { ...identity, revoke }),
    );
    return identity;
  }

  /** The delivery a successful run publishes for an identity. */
  async function delivery(
    identity: Pick<KeyDeliveryIdentity, "recipient">,
    keyText = KEY_TEXT,
  ): Promise<{ artifacts: { id: number; name: string }[]; zip: Uint8Array }> {
    const fingerprint = await recipientFingerprint(identity.recipient);
    const sealed = await seal(
      identity.recipient,
      new TextEncoder().encode(keyText),
    );
    return {
      artifacts: [{ id: 7, name: `test-records-key-${fingerprint}` }],
      zip: storedZip(
        `${fingerprint}.sealed`,
        new TextEncoder().encode(JSON.stringify(sealed)),
      ),
    };
  }

  beforeEach(async () => {
    home = await Deno.makeTempDir({ prefix: "test-records-key-" });
    urls = [];
  });

  afterEach(async () => {
    await Deno.remove(home, { recursive: true }).catch(() => {});
  });

  describe("requestCommand()", () => {
    it("stores an identity with owner-only permissions and dispatches", async () => {
      withStub({});

      await requestCommand(deps);

      const path = join(
        home,
        "commonfabric",
        "test-records-pending-identity.json",
      );
      const identity = JSON.parse(await Deno.readTextFile(path));
      expect(identity.recipient.startsWith("cfr1")).toBe(true);
      expect(Deno.statSync(path).mode! & 0o777).toBe(0o600);
      expect(urls.some((line) => line.includes("/dispatches"))).toBe(true);
    });

    it("keeps an existing identity and prints instructions without a token", async () => {
      const identity = await storeIdentity();
      withFetch(
        (() => {
          throw new Error("no request expected");
        }) as unknown as typeof fetch,
      );
      deps.githubTokens = () => Promise.resolve([]);

      await requestCommand(deps);

      const stored = JSON.parse(
        await Deno.readTextFile(
          join(home, "commonfabric", "test-records-pending-identity.json"),
        ),
      );
      expect(stored.recipient).toBe(identity.recipient);
      expect(urls).toEqual([]);
    });

    it("falls back to instructions when the dispatch is refused", async () => {
      await storeIdentity();
      withStub({ dispatchStatus: 403 });

      await requestCommand(deps);
      expect(urls.some((line) => line.includes("/dispatches"))).toBe(true);
    });

    describe("what it asks to revoke", () => {
      const ID = "0123456789abcdef0123456789abcdef01234567";

      /**
       * The `revoke` input request sends, and the value the instructions
       * it prints for a browser give, with `installed` as the key here.
       */
      async function asked(
        installed?: string,
      ): Promise<{ sent: unknown; printed: string | undefined }> {
        await storeIdentity(true);
        if (installed !== undefined) {
          await Deno.writeTextFile(
            join(home, "commonfabric", "test-records-key.json"),
            installed,
          );
        }
        withStub({ dispatchStatus: 403 });
        let sent: unknown;
        const inner = deps.fetchImpl;
        deps.fetchImpl = ((input: URL | RequestInfo, init?: RequestInit) => {
          if (String(input).endsWith("/dispatches")) {
            sent = JSON.parse(String(init?.body)).inputs.revoke;
          }
          return inner(input, init);
        }) as typeof fetch;
        const said: string[] = [];
        const log = console.log;
        console.log = (line: string) => said.push(line);
        try {
          await requestCommand(deps);
        } finally {
          console.log = log;
        }
        return {
          sent,
          printed: said.join("\n").match(/^ +Revoke: (\S+)$/m)?.[1],
        };
      }

      it("asks to revoke nothing from a machine with no key", async () => {
        expect(await asked()).toEqual({ sent: "none", printed: "none" });
      });

      it("asks to revoke the key installed here", async () => {
        const key = JSON.stringify({
          ...JSON.parse(KEY_TEXT),
          private_key_id: ID,
        });
        expect(await asked(key)).toEqual({ sent: ID, printed: ID });
      });
    });

    it("asks for the same mint when run again", async () => {
      await Deno.mkdir(join(home, "commonfabric"));
      const keyId = "0123456789abcdef0123456789abcdef01234567";
      const key = join(home, "commonfabric", "test-records-key.json");
      await Deno.writeTextFile(
        key,
        JSON.stringify({ ...JSON.parse(KEY_TEXT), private_key_id: keyId }),
      );
      withStub({});
      const sent: unknown[] = [];
      const inner = deps.fetchImpl;
      deps.fetchImpl = ((input: URL | RequestInfo, init?: RequestInit) => {
        if (String(input).endsWith("/dispatches")) {
          sent.push(JSON.parse(String(init?.body)).inputs);
        }
        return inner(input, init);
      }) as typeof fetch;

      await requestCommand(deps);
      await Deno.remove(key);
      await requestCommand(deps);

      expect(sent).toHaveLength(2);
      expect(sent[0]).toMatchObject({ revoke: keyId });
      expect(sent[1]).toEqual(sent[0]);
    });

    it("starts no second run while the mint has one", async () => {
      for (
        const [run, dispatches] of [
          [{ status: "in_progress", conclusion: undefined }, 0],
          [{ conclusion: "success" }, 0],
          [{ conclusion: "failure" }, 1],
        ] as const
      ) {
        urls = [];
        const identity = await storeIdentity();
        withStub({
          runPages: [[mintRun(identity.recipient, run)]],
          ...(await delivery(identity)),
        });
        await requestCommand(deps);
        expect(urls.filter((line) => line.includes("/dispatches")))
          .toHaveLength(dispatches);
      }
    });

    it("sends only inputs the minting workflow takes", async () => {
      // GitHub refuses a dispatch naming an input the workflow does not
      // declare, so the two have to agree.
      await storeIdentity();
      withStub({});
      let inputs: string[] = [];
      const inner = deps.fetchImpl;
      deps.fetchImpl = ((input: URL | RequestInfo, init?: RequestInit) => {
        if (String(input).endsWith("/dispatches")) {
          inputs = Object.keys(JSON.parse(String(init?.body)).inputs);
        }
        return inner(input, init);
      }) as typeof fetch;

      await requestCommand(deps);

      const workflow = parseYaml(
        await Deno.readTextFile(
          fromFileUrl(
            new URL(
              "../.github/workflows/test-records-mint.yml",
              import.meta.url,
            ),
          ),
        ),
      ) as { on: { workflow_dispatch: { inputs: Record<string, unknown> } } };
      // A checkout that sends no revocation gets what its tool expects.
      expect(workflow.on.workflow_dispatch.inputs.revoke).toMatchObject({
        default: "all",
      });
      const declared = Object.keys(workflow.on.workflow_dispatch.inputs);
      expect(inputs.length).toBeGreaterThan(0);
      expect(inputs.filter((name) => !declared.includes(name))).toEqual([]);
    });

    it("finds the workflow running one login's mints one at a time", async () => {
      // A mint that revokes every key must not be overtaken by one that
      // would make a key after it, and the revocation must reach the
      // script that mints.
      const text = await Deno.readTextFile(
        fromFileUrl(
          new URL(
            "../.github/workflows/test-records-mint.yml",
            import.meta.url,
          ),
        ),
      );
      const workflow = parseYaml(text) as {
        concurrency: Record<string, unknown>;
      };
      // Waiting runs queue in order rather than a newer one cancelling
      // the one before it.
      expect(workflow.concurrency).toEqual({
        group: "test-records-mint-${{ inputs.username || github.actor }}",
        "cancel-in-progress": false,
        queue: "max",
      });
      expect(text).toContain("MINT_REVOKE: ${{ inputs.revoke }}");
      expect(text).toContain('--revoke "${MINT_REVOKE:-all}"');
    });

    it("prints instructions when the token cannot name its owner", async () => {
      await storeIdentity();
      withStub({ loginStatus: 403 });

      await requestCommand(deps);
      expect(urls.some((line) => line.includes("/dispatches"))).toBe(false);
    });
  });

  describe("collectCommand()", () => {
    it("throws without a stored identity", async () => {
      withStub({});
      await expect(collectCommand(deps)).rejects.toThrow(
        "No delivery identity",
      );
    });

    it("downloads, opens, validates, and installs the delivered key", async () => {
      const identity = await storeIdentity();
      const published = await delivery(identity);
      withStub({
        login: "OctoCat",
        runPages: [[mintRun(identity.recipient)]],
        ...published,
      });

      expect(await collectCommand(deps)).toBe(0);

      const installed = join(home, "commonfabric", "test-records-key.json");
      expect(await Deno.readTextFile(installed)).toBe(KEY_TEXT);
      expect(Deno.statSync(installed).mode! & 0o777).toBe(0o600);
      // The identity served this mint, and the next one gets its own.
      await expect(
        Deno.stat(
          join(home, "commonfabric", "test-records-pending-identity.json"),
        ),
      ).rejects.toThrow(Deno.errors.NotFound);
    });

    describe("when installing stops part way", () => {
      const pendingPath = () =>
        join(home, "commonfabric", "test-records-pending-identity.json");

      /** A workstation with a delivery waiting for its stored identity. */
      async function waiting(): Promise<void> {
        const identity = await storeIdentity();
        const published = await delivery(identity);
        withStub({ runPages: [[mintRun(identity.recipient)]], ...published });
      }

      it("can collect again when the key could not be written", async () => {
        await waiting();
        const staged = join(home, "commonfabric", "test-records-key.json.new");
        await Deno.mkdir(staged);
        await expect(collectCommand(deps)).rejects.toThrow();

        await Deno.remove(staged);
        expect(await collectCommand(deps)).toBe(0);
      });

      it("leaves no identity beside a key not put in place", async () => {
        // It would be taken for that of the next mint.
        await waiting();
        await Deno.mkdir(join(home, "commonfabric", "test-records-key.json"));
        await expect(collectCommand(deps)).rejects.toThrow();

        await expect(Deno.stat(pendingPath())).rejects.toThrow(
          Deno.errors.NotFound,
        );
      });
    });

    it("asks to retry while the minting run is still going", async () => {
      const identity = await storeIdentity();
      withStub({
        runPages: [[mintRun(identity.recipient, { status: "in_progress" })]],
      });

      expect(await collectCommand(deps)).toBe(1);
    });

    it("names the run that failed", async () => {
      const identity = await storeIdentity();
      withStub({
        runPages: [[mintRun(identity.recipient, { conclusion: "failure" })]],
      });

      const failure = collectCommand(deps);
      await expect(failure).rejects.toThrow("finished as failure");
      // Collecting again would only find the same run.
      await expect(failure).rejects.toThrow(
        "Run `deno task test-records-key setup` to ask for the same mint",
      );
    });

    it("throws when no run is minting for this recipient", async () => {
      await storeIdentity();
      withStub({
        runPages: [[mintRun("cfr1someone-else", { actor: "someone-else" })]],
      });

      await expect(collectCommand(deps)).rejects.toThrow("No minting run");
    });

    it("identifies a run that does not name the recipient by its delivery", async () => {
      const identity = await storeIdentity();
      const published = await delivery(identity);
      withStub({
        runPages: [[mintRun(identity.recipient, { named: false })]],
        ...published,
      });

      expect(await collectCommand(deps)).toBe(0);
      expect(
        await Deno.readTextFile(
          join(home, "commonfabric", "test-records-key.json"),
        ),
      ).toBe(KEY_TEXT);
    });

    it("passes over a delivery-less run someone else dispatched", async () => {
      const identity = await storeIdentity();
      const published = await delivery(identity);
      withStub({
        runPages: [[
          mintRun("cfr1someone-else", { id: 9, actor: "someone-else" }),
          mintRun(identity.recipient, { named: false }),
        ]],
        ...published,
      });

      expect(await collectCommand(deps)).toBe(0);
      expect(urls.some((line) => line.includes("/runs/9/artifacts"))).toBe(
        false,
      );
    });

    it("refuses a key minted for someone else", async () => {
      const identity = await storeIdentity();
      const published = await delivery(identity);
      withStub({
        login: "someone-else",
        runPages: [[mintRun(identity.recipient)]],
        ...published,
      });

      await expect(collectCommand(deps)).rejects.toThrow("minted for");
    });

    it("throws when the run published no delivery", async () => {
      const identity = await storeIdentity();
      withStub({ runPages: [[mintRun(identity.recipient)]], artifacts: [] });

      await expect(collectCommand(deps)).rejects.toThrow(
        "published no delivery",
      );
    });

    it("names the status when the artifact listing fails", async () => {
      const identity = await storeIdentity();
      withStub({
        runPages: [[mintRun(identity.recipient)]],
        artifactStatus: 500,
      });

      await expect(collectCommand(deps)).rejects.toThrow(
        "Listing the artifacts of run 42 failed: HTTP 500",
      );
    });

    it("throws when the delivery download fails", async () => {
      const identity = await storeIdentity();
      const published = await delivery(identity);
      withStub({
        runPages: [[mintRun(identity.recipient)]],
        artifacts: published.artifacts,
        zipStatus: 410,
      });

      await expect(collectCommand(deps)).rejects.toThrow(
        "Downloading the delivery failed",
      );
    });

    it("throws when the delivery zip holds no sealed key", async () => {
      const identity = await storeIdentity();
      const published = await delivery(identity);
      withStub({
        runPages: [[mintRun(identity.recipient)]],
        artifacts: published.artifacts,
        zip: storedZip("readme.txt", new TextEncoder().encode("hi")),
      });

      await expect(collectCommand(deps)).rejects.toThrow("holds no sealed key");
    });

    it("throws without any usable token", async () => {
      await storeIdentity();
      withStub({});
      deps.githubTokens = () => Promise.resolve([]);
      await expect(collectCommand(deps)).rejects.toThrow(
        "No GitHub token was found",
      );
    });

    it("keeps the key beside the identity under a plain home", async () => {
      const identity = await generateIdentity();
      await Deno.mkdir(join(home, ".config", "commonfabric"), {
        recursive: true,
      });
      await Deno.writeTextFile(
        join(
          home,
          ".config",
          "commonfabric",
          "test-records-pending-identity.json",
        ),
        JSON.stringify(identity),
      );
      const published = await delivery(identity);
      withStub({ runPages: [[mintRun(identity.recipient)]], ...published });
      deps.env = (name) => name === "HOME" ? home : undefined;

      expect(await collectCommand(deps)).toBe(0);
      expect(
        await Deno.readTextFile(
          join(home, ".config", "commonfabric", "test-records-key.json"),
        ),
      ).toBe(KEY_TEXT);
    });

    it("installs the key leaving profiles and harness settings as they were", async () => {
      // A profile may be kept read-only or minimal on purpose, and a
      // harness may already carry the variable.
      const identity = await storeIdentity();
      const published = await delivery(identity);
      withStub({ runPages: [[mintRun(identity.recipient)]], ...published });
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

      expect(await collectCommand(deps)).toBe(0);

      expect(await Deno.readTextFile(bashrc)).toBe("alias l=ls\n");
      await expect(Deno.stat(join(home, ".bash_profile"))).rejects.toThrow(
        Deno.errors.NotFound,
      );
      expect(await Deno.readTextFile(settings)).toBe('{"theme":"auto"}');
      expect(
        await Deno.readTextFile(
          join(home, "commonfabric", "test-records-key.json"),
        ),
      ).toBe(KEY_TEXT);
    });

    describe("what it says about the key test runs use", () => {
      /** What collecting prints, with the variable set to `named`. */
      async function collected(named: string | undefined): Promise<string> {
        const identity = await storeIdentity();
        const published = await delivery(identity);
        withStub({ runPages: [[mintRun(identity.recipient)]], ...published });
        const inner = deps.env;
        deps.env = (name) =>
          name === "CF_TEST_RECORDS_KEY_FILE" ? named : inner(name);
        const printed: string[] = [];
        const log = console.log;
        console.log = (line: string) => printed.push(line);
        try {
          expect(await collectCommand(deps)).toBe(0);
        } finally {
          console.log = log;
        }
        return printed.join("\n");
      }

      it("says test runs report with it when nothing names another", async () => {
        const said = await collected(undefined);
        expect(said).toContain("report with this key");
        expect(said).not.toContain("is set to");
      });

      it("says test runs report with it through the legacy path", async () => {
        const legacy = join(home, "common-fabric", "test-records-key.json");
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

    it("throws with nowhere to keep the identity", async () => {
      withStub({});
      deps.env = () => undefined;

      await expect(collectCommand(deps)).rejects.toThrow(
        "Neither XDG_CONFIG_HOME nor HOME is set.",
      );
    });

    it("throws when the token cannot read the collector's login", async () => {
      await storeIdentity();
      withStub({ loginStatus: 403 });

      await expect(collectCommand(deps)).rejects.toThrow(
        "GitHub would not say who you are",
      );
    });

    it("names the status when the run listing fails", async () => {
      await storeIdentity();
      withStub({ runsStatus: 500 });

      await expect(collectCommand(deps)).rejects.toThrow(
        "Listing minting runs failed: HTTP 500",
      );
    });

    it("names the endpoint it could not reach", async () => {
      await storeIdentity();
      withFetch(
        (() =>
          Promise.reject(new TypeError("connection refused"))) as typeof fetch,
      );

      await expect(collectCommand(deps)).rejects.toThrow(
        "Cannot reach https://api.github.com: connection refused",
      );
    });

    it("refuses a delivery sealed to another identity", async () => {
      const identity = await storeIdentity();
      const stranger = await generateIdentity();
      const fingerprint = await recipientFingerprint(identity.recipient);
      const sealed = await seal(
        stranger.recipient,
        new TextEncoder().encode(KEY_TEXT),
      );
      withStub({
        runPages: [[mintRun(identity.recipient)]],
        artifacts: [{ id: 7, name: `test-records-key-${fingerprint}` }],
        zip: storedZip(
          `${fingerprint}.sealed`,
          new TextEncoder().encode(JSON.stringify(sealed)),
        ),
      });

      await expect(collectCommand(deps)).rejects.toThrow(
        "does not open with the identity",
      );
    });

    it("refuses a delivery that is not a key file", async () => {
      const identity = await storeIdentity();
      const published = await delivery(identity, JSON.stringify({ hi: 1 }));
      withStub({ runPages: [[mintRun(identity.recipient)]], ...published });

      await expect(collectCommand(deps)).rejects.toThrow(
        "not a personal test-records key file",
      );
    });

    it("passes over an unnamed run of its own that delivered nothing", async () => {
      const identity = await storeIdentity();
      const published = await delivery(identity);
      withStub({
        runPages: [[
          mintRun(identity.recipient, { id: 9, named: false }),
          mintRun(identity.recipient, { id: 3 }),
        ]],
        ...published,
      });

      // The newest run is this person's, but it published nothing for
      // this recipient, so the delivery of the older named run is the
      // one collected.
      let artifactsFor: string | undefined;
      const inner = deps.fetchImpl;
      deps.fetchImpl = ((input: URL | RequestInfo, init?: RequestInit) => {
        const url = String(input);
        if (url.includes("/runs/9/artifacts")) {
          artifactsFor = url;
          return Promise.resolve(
            new Response(JSON.stringify({ artifacts: [] }), { status: 200 }),
          );
        }
        return inner(input, init);
      }) as typeof fetch;

      expect(await collectCommand(deps)).toBe(0);
      expect(artifactsFor).toBeDefined();
      expect(urls.some((line) => line.includes("/runs/3/artifacts"))).toBe(
        true,
      );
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

    it("collects with the first token GitHub accepts", async () => {
      const identity = await storeIdentity();
      const published = await delivery(identity);
      withStub({ runPages: [[mintRun(identity.recipient)]], ...published });
      refused("stale", 401);
      offering(
        { source: "GH_TOKEN", token: "stale" },
        { source: "`gh auth token`", token: "gh-token" },
      );

      expect(await collectCommand(deps)).toBe(0);
      expect(
        await Deno.readTextFile(
          join(home, "commonfabric", "test-records-key.json"),
        ),
      ).toBe(KEY_TEXT);
      // Only the question of whose it is went out with the refused one.
      expect(
        carried.filter(({ token }) => token === "stale").map(({ url }) => url),
      ).toEqual(["https://api.github.com/user"]);
    });

    it("names each token GitHub refused, and why", async () => {
      await storeIdentity();
      withStub({});
      refused("expired", 401);
      refused("limited", 403);
      offering(
        { source: "GH_TOKEN", token: "expired" },
        { source: "`gh auth token`", token: "limited" },
      );

      const failure = collectCommand(deps);
      await expect(failure).rejects.toThrow("GH_TOKEN: HTTP 401");
      await expect(failure).rejects.toThrow("`gh auth token`: HTTP 403");
    });

    it("stops, rather than trying another token, when GitHub fails", async () => {
      // The next token could belong to someone else.
      await storeIdentity();
      withStub({});
      refused("unlucky", 502);
      offering(
        { source: "GH_TOKEN", token: "unlucky" },
        { source: "`gh auth token`", token: "gh-token" },
      );

      await expect(collectCommand(deps)).rejects.toThrow(
        "Asking GitHub whose GH_TOKEN is failed: HTTP 502",
      );
      expect(carried.some(({ token }) => token === "gh-token")).toBe(false);
    });

    it("goes on with the tokens it has when a later one fails", async () => {
      const identity = await storeIdentity();
      const published = await delivery(identity);
      withStub({ runPages: [[mintRun(identity.recipient)]], ...published });
      refused("flaky", 502);
      offering(
        { source: "GH_TOKEN", token: "gh-token" },
        { source: "`gh auth token`", token: "flaky" },
      );

      expect(await collectCommand(deps)).toBe(0);
    });

    describe("stops at a token that is rate limited rather than refused", () => {
      for (
        const [status, headers] of [
          [403, { "x-ratelimit-remaining": "0" }],
          [429, {}],
        ] as const
      ) {
        it(`with HTTP ${status}`, async () => {
          await storeIdentity();
          withStub({});
          withToken(
            "limited",
            () => new Response("{}", { status, headers }),
          );
          offering(
            { source: "GH_TOKEN", token: "limited" },
            { source: "`gh auth token`", token: "gh-token" },
          );

          await expect(collectCommand(deps)).rejects.toThrow(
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
      const identity = await storeIdentity();
      const published = await delivery(identity);
      withStub({ runPages: [[mintRun(identity.recipient)]], ...published });
      withToken(
        "nameless",
        (url) => url.endsWith("/user") ? new Response("{}") : undefined,
      );
      offering(
        { source: "GH_TOKEN", token: "nameless" },
        { source: "`gh auth token`", token: "gh-token" },
      );

      expect(await collectCommand(deps)).toBe(0);
      expect(
        carried.filter(({ token }) => token === "nameless").map(({ url }) =>
          url
        ),
      ).toEqual(["https://api.github.com/user"]);
    });

    it("leaves out a token of another login", async () => {
      const identity = await storeIdentity();
      const published = await delivery(identity);
      withStub({
        dispatchStatus: 403,
        runPages: [[], [mintRun(identity.recipient)]],
        ...published,
      });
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

      expect(await setupCommand(deps)).toBe(0);
      expect(
        carried.filter(({ token }) => token === "theirs").map(({ url }) => url),
      ).toEqual(["https://api.github.com/user"]);
    });

    it("dispatches with a later token when the first may only read", async () => {
      const identity = await storeIdentity();
      const published = await delivery(identity);
      withStub({ runPages: [[], [mintRun(identity.recipient)]], ...published });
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

      expect(await setupCommand(deps)).toBe(0);
      const dispatches = carried.filter(({ url }) =>
        url.endsWith("/dispatches")
      );
      expect(dispatches.map(({ token }) => token)).toEqual([
        "read-only",
        "gh-token",
      ]);
    });

    it("collects with a later token when the first cannot see the runs", async () => {
      const identity = await storeIdentity();
      const published = await delivery(identity);
      withStub({ runPages: [[mintRun(identity.recipient)]], ...published });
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

      expect(await collectCommand(deps)).toBe(0);
      expect(
        carried.filter(({ url }) => url.endsWith("/zip")).map(({ token }) =>
          token
        ),
      ).toEqual(["unscoped", "gh-token"]);
    });

    it("reports the last refusal when no token may do what was asked", async () => {
      await storeIdentity();
      withStub({});
      for (const token of ["unscoped", "also-unscoped"]) {
        withToken(
          token,
          (url) =>
            url.endsWith("/user") ? undefined : new Response("{}", {
              status: 404,
            }),
        );
      }
      offering(
        { source: "GH_TOKEN", token: "unscoped" },
        { source: "`gh auth token`", token: "also-unscoped" },
      );

      await expect(collectCommand(deps)).rejects.toThrow(
        "Listing minting runs failed: HTTP 404",
      );
    });
  });

  describe("setupCommand()", () => {
    /** A workstation whose login shell is zsh, profile and all. */
    function withShell(): string {
      const inner = deps.env;
      deps.env = (name) => {
        if (name === "HOME") return home;
        if (name === "SHELL") return "/bin/zsh";
        return inner(name);
      };
      return join(home, ".zshenv");
    }

    it("dispatches, waits for the run, and installs the key", async () => {
      const identity = await storeIdentity();
      const published = await delivery(identity);
      withStub({
        runPages: [
          [],
          [mintRun(identity.recipient, { status: "queued" })],
          [mintRun(identity.recipient, { status: "in_progress" })],
          [mintRun(identity.recipient)],
        ],
        ...published,
      });
      const profile = withShell();

      expect(await setupCommand(deps)).toBe(0);

      const installed = join(home, "commonfabric", "test-records-key.json");
      expect(await Deno.readTextFile(installed)).toBe(KEY_TEXT);
      // A test run finds the key where it was installed, so no profile
      // needs to name it.
      await expect(Deno.stat(profile)).rejects.toThrow(Deno.errors.NotFound);
      expect(urls.some((line) => line.includes("/dispatches"))).toBe(true);
    });

    it("follows a run that does not name the recipient to its delivery", async () => {
      const identity = await storeIdentity();
      const published = await delivery(identity);
      withStub({
        runPages: [
          [mintRun(identity.recipient, {
            named: false,
            status: "in_progress",
            conclusion: undefined,
          })],
          [mintRun(identity.recipient, { named: false })],
        ],
        ...published,
      });

      expect(await setupCommand(deps)).toBe(0);
      expect(
        await Deno.readTextFile(
          join(home, "commonfabric", "test-records-key.json"),
        ),
      ).toBe(KEY_TEXT);
    });

    it("keeps watching when the dispatch is refused", async () => {
      const identity = await storeIdentity();
      const published = await delivery(identity);
      withStub({
        dispatchStatus: 403,
        runPages: [[], [mintRun(identity.recipient)]],
        ...published,
      });

      expect(await setupCommand(deps)).toBe(0);
      expect(
        await Deno.readTextFile(
          join(home, "commonfabric", "test-records-key.json"),
        ),
      ).toBe(KEY_TEXT);
    });

    it("ignores a run that predates the dispatch", async () => {
      const identity = await storeIdentity();
      const published = await delivery(identity);
      const failed = mintRun(identity.recipient, {
        id: 1,
        conclusion: "failure",
        created_at: "2026-08-21T02:00:00Z",
      });
      withStub({
        dispatchStatus: 403,
        dispatchDate: "Fri, 21 Aug 2026 03:00:00 GMT",
        runPages: [
          [failed],
          [
            mintRun(identity.recipient, {
              id: 2,
              created_at: "2026-08-21T03:00:01Z",
            }),
            failed,
          ],
        ],
        ...published,
      });

      // The failed run is the one this dispatch answers, so the watch
      // must not report it as this attempt's outcome.
      expect(await setupCommand(deps)).toBe(0);
      expect(urls.some((line) => line.includes("/runs/2/artifacts"))).toBe(
        true,
      );
    });

    it("takes up a run already going instead of starting another", async () => {
      const identity = await storeIdentity();
      const published = await delivery(identity);
      const going = mintRun(identity.recipient, {
        id: 5,
        status: "in_progress",
        conclusion: undefined,
        created_at: "2026-08-21T03:00:00Z",
      });
      withStub({
        listDate: "Fri, 21 Aug 2026 03:00:01 GMT",
        runPages: [
          [going],
          [going],
          [mintRun(identity.recipient, {
            id: 5,
            created_at: "2026-08-21T03:00:00Z",
          })],
        ],
        ...published,
      });

      expect(await setupCommand(deps)).toBe(0);
      expect(urls.some((line) => line.includes("/dispatches"))).toBe(false);
      expect(
        await Deno.readTextFile(
          join(home, "commonfabric", "test-records-key.json"),
        ),
      ).toBe(KEY_TEXT);
    });

    it("starts its own run rather than one it cannot identify", async () => {
      const identity = await storeIdentity();
      const published = await delivery(identity);
      const opaque = mintRun(identity.recipient, {
        id: 4,
        named: false,
        status: "in_progress",
        conclusion: undefined,
        created_at: "2026-08-21T02:00:00Z",
      });
      withStub({
        dispatchedRun: 6,
        runPages: [
          [opaque],
          [
            mintRun(identity.recipient, {
              id: 6,
              created_at: "2026-08-21T03:00:01Z",
            }),
            opaque,
          ],
        ],
        ...published,
      });

      // A run of this person's under a name that says nothing about
      // what it is minting could be for another identity of theirs.
      expect(await setupCommand(deps)).toBe(0);
      expect(urls.some((line) => line.includes("/dispatches"))).toBe(true);
      expect(urls.some((line) => line.includes("/runs/6/artifacts"))).toBe(
        true,
      );
    });

    it("collects a delivery an earlier run left waiting", async () => {
      const identity = await storeIdentity();
      const published = await delivery(identity);
      withStub({ runPages: [[mintRun(identity.recipient)]], ...published });

      expect(await setupCommand(deps)).toBe(0);
      expect(urls.some((line) => line.includes("/dispatches"))).toBe(false);
      expect(
        await Deno.readTextFile(
          join(home, "commonfabric", "test-records-key.json"),
        ),
      ).toBe(KEY_TEXT);
    });

    it("raises a dispatch that failed for any other reason", async () => {
      await storeIdentity();
      withStub({ dispatchStatus: 500 });

      await expect(setupCommand(deps)).rejects.toThrow(
        "Dispatching the minting workflow failed: HTTP 500",
      );
    });

    it("raises a dispatch that does not say which run it started", async () => {
      await storeIdentity();
      withStub({});
      const inner = deps.fetchImpl;
      deps.fetchImpl =
        ((input: URL | RequestInfo, init?: RequestInit) =>
          String(input).endsWith("/dispatches")
            ? Promise.resolve(new Response("{}", { status: 200 }))
            : inner(input, init)) as typeof fetch;

      await expect(setupCommand(deps)).rejects.toThrow(
        "did not say which run it started",
      );
    });

    it("installs the key from a run created before the dispatch answered", async () => {
      // GitHub creates the run while it handles the dispatch, so the
      // run's creation time can be a second earlier than the time
      // GitHub's answers carry from then on.
      const identity = await storeIdentity();
      const published = await delivery(identity);
      const created = "2026-08-21T03:00:00Z";
      withStub({
        dispatchDate: "Fri, 21 Aug 2026 03:00:01 GMT",
        listDate: "Fri, 21 Aug 2026 03:00:01 GMT",
        runPages: [
          [],
          [mintRun(identity.recipient, {
            status: "in_progress",
            conclusion: undefined,
            created_at: created,
          })],
          [mintRun(identity.recipient, { created_at: created })],
        ],
        ...published,
      });

      expect(await setupCommand(deps)).toBe(0);
      expect(
        await Deno.readTextFile(
          join(home, "commonfabric", "test-records-key.json"),
        ),
      ).toBe(KEY_TEXT);
    });

    it("names the dispatched run's failure when the run does not name its recipient", async () => {
      const identity = await storeIdentity();
      withStub({
        runPages: [
          [],
          [mintRun(identity.recipient, {
            named: false,
            conclusion: "failure",
          })],
        ],
      });

      await expect(setupCommand(deps)).rejects.toThrow(
        "The minting run finished as failure",
      );
    });

    it("raises a dispatched run it cannot read", async () => {
      await storeIdentity();
      withStub({ runPages: [[]] });

      await expect(setupCommand(deps)).rejects.toThrow(
        "Reading minting run 42 failed: HTTP 404",
      );
    });

    it("names the run that failed instead of waiting on it", async () => {
      const identity = await storeIdentity();
      withStub({
        runPages: [[mintRun(identity.recipient, { conclusion: "failure" })]],
      });

      await expect(setupCommand(deps)).rejects.toThrow("finished as failure");
    });

    it("says a cancelled run may have stopped part way, and to ask again", async () => {
      const identity = await storeIdentity();
      withStub({
        runPages: [[mintRun(identity.recipient, { conclusion: "cancelled" })]],
      });

      const failure = setupCommand(deps);
      await expect(failure).rejects.toThrow("It may have stopped part way.");
      await expect(failure).rejects.toThrow("ask for the same mint again");
    });

    it("keeps the installed key rather than minting a second one", async () => {
      await Deno.mkdir(join(home, "commonfabric"), { recursive: true });
      await Deno.writeTextFile(
        join(home, "commonfabric", "test-records-key.json"),
        KEY_TEXT,
      );
      withStub({});
      const profile = withShell();

      expect(await setupCommand(deps)).toBe(0);

      await expect(Deno.stat(profile)).rejects.toThrow(Deno.errors.NotFound);
      // It asks whether the key still works, and
      // starts nothing.
      expect(urls.some((line) => line.includes("/dispatches"))).toBe(false);
      expect(urls.some((line) => line.includes("oauth2.googleapis.com")))
        .toBe(true);
    });

    it("takes up a run already going even with a key installed", async () => {
      const identity = await storeIdentity();
      await Deno.writeTextFile(
        join(home, "commonfabric", "test-records-key.json"),
        KEY_TEXT,
      );
      const published = await delivery(identity, OTHER_KEY_TEXT);
      const going = mintRun(identity.recipient, {
        id: 11,
        status: "in_progress",
        conclusion: undefined,
      });
      withStub({
        runPages: [[going], [mintRun(identity.recipient, { id: 11 })]],
        ...published,
      });

      // The run was dispatched to replace this key, so standing down on
      // the installed one is how a person ends up holding a dead key.
      expect(await setupCommand(deps)).toBe(0);
      expect(urls.some((line) => line.includes("/dispatches"))).toBe(false);
      expect(
        await Deno.readTextFile(
          join(home, "commonfabric", "test-records-key.json"),
        ),
      ).toBe(OTHER_KEY_TEXT);
    });

    it("mints a replacement for a key that is no longer accepted", async () => {
      // The identity an earlier version kept beside the key.
      const identity = await storeIdentity(true);
      await Deno.writeTextFile(
        join(home, "commonfabric", "test-records-key.json"),
        KEY_TEXT,
      );
      const published = await delivery(identity);
      withStub({
        keyStatus: 400,
        runPages: [[mintRun(identity.recipient)]],
        ...published,
      });
      await publishingToDispatched(identity);

      // A mint that failed after revoking leaves a file naming a key
      // nothing accepts; setup must not take it for a working one.
      expect(await setupCommand(deps)).toBe(0);
      expect(
        await Deno.readTextFile(
          join(home, "commonfabric", "test-records-key.json"),
        ),
      ).toBe(KEY_TEXT);
      expect(urls.some((line) => line.includes("oauth2.googleapis.com"))).toBe(
        true,
      );
    });

    it("replaces a key file that cannot sign", async () => {
      const identity = await storeIdentity();
      await Deno.writeTextFile(
        join(home, "commonfabric", "test-records-key.json"),
        JSON.stringify({
          client_email: "test-records-gh-octocat@p.iam.gserviceaccount.com",
          private_key: "not a key",
          token_uri: "https://oauth2.googleapis.com/token",
          cf_username: "octocat",
        }),
      );
      const published = await delivery(identity);
      withStub({ runPages: [[mintRun(identity.recipient)]], ...published });
      await publishingToDispatched(identity);

      // Nothing will accept it, so there is no asking to be done.
      expect(await setupCommand(deps)).toBe(0);
      expect(
        await Deno.readTextFile(
          join(home, "commonfabric", "test-records-key.json"),
        ),
      ).toBe(KEY_TEXT);
      expect(urls.some((line) => line.includes("oauth2.googleapis.com")))
        .toBe(false);
    });

    it("keeps a key the endpoint could not be asked about", async () => {
      await Deno.mkdir(join(home, "commonfabric"), { recursive: true });
      await Deno.writeTextFile(
        join(home, "commonfabric", "test-records-key.json"),
        KEY_TEXT,
      );
      withStub({});
      const inner = deps.fetchImpl;
      deps.fetchImpl = ((input: URL | RequestInfo, init?: RequestInit) => {
        if (String(input).includes("oauth2.googleapis.com")) {
          return Promise.reject(new TypeError("connection refused"));
        }
        return inner(input, init);
      }) as typeof fetch;

      expect(await setupCommand(deps)).toBe(0);
      expect(urls.some((line) => line.includes("/dispatches"))).toBe(false);
    });

    it("keeps a working key while GitHub cannot say who this is", async () => {
      await Deno.mkdir(join(home, "commonfabric"), { recursive: true });
      await Deno.writeTextFile(
        join(home, "commonfabric", "test-records-key.json"),
        KEY_TEXT,
      );
      withStub({ loginStatus: 502 });

      expect(await setupCommand(deps)).toBe(0);
      expect(urls.some((line) => line.includes("/dispatches"))).toBe(false);
    });

    it("keeps a key it could not ask about", async () => {
      await Deno.mkdir(join(home, "commonfabric"), { recursive: true });
      await Deno.writeTextFile(
        join(home, "commonfabric", "test-records-key.json"),
        KEY_TEXT,
      );
      withStub({ keyStatus: 503 });

      expect(await setupCommand(deps)).toBe(0);
      expect(urls.some((line) => line.includes("/dispatches"))).toBe(false);
    });

    /**
     * Has each dispatch publish its delivery sealed to the recipient it
     * names, as the minting workflow does, and returns the inputs of the
     * dispatches made, which it fills in as they happen.
     */
    async function publishingToDispatched(
      identity: Pick<KeyDeliveryIdentity, "recipient">,
    ): Promise<{ recipient: string; revoke: string }[]> {
      const dispatched: { recipient: string; revoke: string }[] = [];
      let published = await delivery(identity);
      const inner = deps.fetchImpl;
      deps.fetchImpl =
        (async (input: URL | RequestInfo, init?: RequestInit) => {
          const url = String(input);
          if (url.endsWith("/dispatches")) {
            const inputs = JSON.parse(String(init?.body)).inputs;
            dispatched.push({
              recipient: inputs.recipient,
              revoke: inputs.revoke,
            });
            published = await delivery({ recipient: inputs.recipient });
          }
          if (url.includes("/artifacts?")) {
            return new Response(
              JSON.stringify({ artifacts: published.artifacts }),
            );
          }
          if (url.endsWith("/zip")) {
            return new Response(published.zip as unknown as BodyInit);
          }
          return inner(input, init);
        }) as typeof fetch;
      return dispatched;
    }

    describe("what a mint from this machine revokes", () => {
      const ID = "0123456789abcdef0123456789abcdef01234567";

      /**
       * What the dispatch `setup` with these flags makes asks to revoke,
       * and whether it seals the key to the identity stored here. The
       * delivery is sealed to whichever recipient the dispatch names.
       */
      async function revokes(
        flags: string[],
        installed?: string,
        keyStatus?: number,
        pending?: { revoke: string; runs?: Record<string, unknown>[] },
      ): Promise<{ sent: unknown[]; storedRecipient: boolean }> {
        // An identity not pending is one an earlier version kept.
        const identity = await storeIdentity(
          pending === undefined,
          pending?.revoke,
        );
        if (installed !== undefined) {
          await Deno.writeTextFile(
            join(home, "commonfabric", "test-records-key.json"),
            installed,
          );
        }
        withStub({
          runPages: [[
            mintRun("cfr1elsewhere", { actor: "someone-else" }),
            ...(pending?.runs ?? []).map((run) =>
              mintRun(identity.recipient, { id: 99, ...run })
            ),
          ]],
          ...(await delivery(identity)),
          ...(keyStatus !== undefined ? { keyStatus } : {}),
        });
        const dispatched = await publishingToDispatched(identity);

        expect(await runCli(["setup", ...flags], deps)).toBe(0);
        return {
          sent: dispatched.map(({ revoke }) => revoke),
          storedRecipient: dispatched.every(({ recipient }) =>
            recipient === identity.recipient
          ),
        };
      }

      /** The installed key, carrying its id as a minted one does. */
      const withId = () =>
        JSON.stringify({ ...JSON.parse(KEY_TEXT), private_key_id: ID });

      it("revokes nothing from a machine with no key", async () => {
        expect(await revokes([])).toEqual({
          sent: ["none"],
          storedRecipient: true,
        });
      });

      it("revokes the key a rotation replaces, and no other", async () => {
        // The new key goes to a new identity: the stored one sat beside
        // the key being replaced, so it may have been exposed with it.
        expect(await revokes(["--rotate"], withId())).toEqual({
          sent: [ID],
          storedRecipient: false,
        });
      });

      it("revokes the key that is no longer accepted", async () => {
        expect(await revokes([], withId(), 400)).toEqual({
          sent: [ID],
          storedRecipient: false,
        });
      });

      it("tells a team member to revoke the same", async () => {
        for (
          const [flag, revoke] of Object.entries({
            "--rotate": ID,
            "--everywhere": "all",
          })
        ) {
          await storeIdentity(true);
          await Deno.writeTextFile(
            join(home, "commonfabric", "test-records-key.json"),
            withId(),
          );
          // No team member starts the run, so the wait for it never ends.
          withStub({ dispatchStatus: 403 });
          const said: string[] = [];
          const log = console.log;
          console.log = (line: string) => said.push(line);
          try {
            await expect(runCli(["setup", flag], deps)).rejects.toThrow(
              "the watch outlasted the stubbed runs",
            );
          } finally {
            console.log = log;
          }
          expect(said.join("\n")).toMatch(
            new RegExp(`^ +Revoke: ${revoke}$`, "m"),
          );
          await Deno.remove(
            join(home, "commonfabric", "test-records-pending-identity.json"),
          );
        }
      });

      describe("with a mint not installed yet", () => {
        // A team member may already have been given its recipient.

        it("asks for the same mint again, whatever the flags", async () => {
          for (const flags of [[], ["--rotate"]]) {
            for (const revoke of [ID, "all"]) {
              expect(await revokes(flags, withId(), undefined, { revoke }))
                .toEqual({ sent: [revoke], storedRecipient: true });
            }
          }
        });

        it("asks for it again when its run ended without a key", async () => {
          // The installed key still works, and is being replaced.
          for (const conclusion of ["failure", "cancelled"]) {
            expect(
              await revokes([], withId(), undefined, {
                revoke: "all",
                runs: [{ conclusion }],
              }),
            ).toEqual({ sent: ["all"], storedRecipient: true });
          }
        });

        it("starts another to revoke everywhere, whatever became of it", async () => {
          // It may have been asked to revoke less, or have finished before
          // the key that leaked was made, and its identity may have leaked.
          for (const revoke of [ID, "all"]) {
            for (
              const run of [
                { status: "in_progress", conclusion: undefined },
                { status: "completed", conclusion: "success" },
              ]
            ) {
              expect(
                await revokes(["--everywhere"], withId(), undefined, {
                  revoke,
                  runs: [run],
                }),
              ).toEqual({ sent: ["all"], storedRecipient: false });
            }
          }
        });
      });

      it("revokes every key everywhere", async () => {
        for (const flags of [["--everywhere"], ["--rotate", "--everywhere"]]) {
          expect(await revokes(flags, withId())).toEqual({
            sent: ["all"],
            storedRecipient: false,
          });
        }
      });

      it("revokes every key when the key file does not say which it is", async () => {
        expect(await revokes(["--rotate"], KEY_TEXT)).toEqual({
          sent: ["all"],
          storedRecipient: false,
        });
      });
    });

    it("mints a replacement when asked to rotate", async () => {
      const identity = await storeIdentity(true);
      await Deno.writeTextFile(
        join(home, "commonfabric", "test-records-key.json"),
        KEY_TEXT,
      );
      withStub({ runPages: [[mintRun(identity.recipient)]] });
      const dispatched = await publishingToDispatched(identity);

      // An identity an earlier version kept beside the key delivered that
      // key, so a delivery still waiting for it is not collected in place
      // of a new mint.
      expect(await setupCommand(deps, { rotate: "here" })).toBe(0);
      expect(dispatched).toHaveLength(1);
    });

    it("takes up a run already going when asked to rotate", async () => {
      // The run a stopped rotation started mints the key that replaces
      // this one, so a second mint would only revoke that one.
      const identity = await storeIdentity();
      await Deno.writeTextFile(
        join(home, "commonfabric", "test-records-key.json"),
        KEY_TEXT,
      );
      const published = await delivery(identity, OTHER_KEY_TEXT);
      const going = mintRun(identity.recipient, {
        id: 12,
        status: "in_progress",
        conclusion: undefined,
      });
      withStub({
        runPages: [[going], [mintRun(identity.recipient, { id: 12 })]],
        ...published,
      });

      expect(await setupCommand(deps, { rotate: "here" })).toBe(0);
      expect(urls.some((line) => line.includes("/dispatches"))).toBe(false);
      expect(
        await Deno.readTextFile(
          join(home, "commonfabric", "test-records-key.json"),
        ),
      ).toBe(OTHER_KEY_TEXT);
    });

    it("throws without any usable token", async () => {
      withStub({});
      deps.githubTokens = () => Promise.resolve([]);
      await expect(setupCommand(deps)).rejects.toThrow(
        "No GitHub token was found",
      );
    });

    it("throws when the token cannot name its owner", async () => {
      withStub({ loginStatus: 403 });

      await expect(setupCommand(deps)).rejects.toThrow(
        "GitHub would not say who you are",
      );
    });

    it("says so when the run it watched delivered nothing", async () => {
      const identity = await storeIdentity();
      withStub({
        runPages: [[mintRun(identity.recipient)]],
        artifacts: [],
      });

      await expect(setupCommand(deps)).rejects.toThrow(
        "published no delivery",
      );
    });

    it("installs over a key file that will not parse", async () => {
      const identity = await storeIdentity();
      await Deno.writeTextFile(
        join(home, "commonfabric", "test-records-key.json"),
        "not a key file",
      );
      const published = await delivery(identity);
      withStub({ runPages: [[mintRun(identity.recipient)]], ...published });
      await publishingToDispatched(identity);

      expect(await setupCommand(deps)).toBe(0);
      expect(
        await Deno.readTextFile(
          join(home, "commonfabric", "test-records-key.json"),
        ),
      ).toBe(KEY_TEXT);
    });

    it("says it is waiting once, however long it waits", async () => {
      const identity = await storeIdentity();
      const published = await delivery(identity);
      withStub({
        dispatchStatus: 403,
        runPages: [[], [], [], [mintRun(identity.recipient)]],
        ...published,
      });

      expect(await setupCommand(deps)).toBe(0);
      expect(urls.filter((line) => line.includes("/runs?")).length).toBe(4);
    });

    it("watches a run it can only attribute by who started it", async () => {
      const identity = await storeIdentity();
      const published = await delivery(identity);
      const going = mintRun(identity.recipient, {
        id: 8,
        named: false,
        status: "in_progress",
        conclusion: undefined,
        created_at: "2026-08-21T03:00:01Z",
      });
      withStub({
        dispatchStatus: 403,
        dispatchDate: "Fri, 21 Aug 2026 03:00:00 GMT",
        runPages: [
          [],
          [going],
          [mintRun(identity.recipient, {
            id: 8,
            named: false,
            created_at: "2026-08-21T03:00:01Z",
          })],
        ],
        ...published,
      });

      expect(await setupCommand(deps)).toBe(0);
      expect(urls.some((line) => line.includes("/runs/8/artifacts"))).toBe(
        true,
      );
    });

    it("stops examining runs from before the watch began", async () => {
      const identity = await storeIdentity();
      const published = await delivery(identity);
      const stale = mintRun(identity.recipient, {
        id: 1,
        named: false,
        created_at: "2026-08-21T02:00:00Z",
      });
      withStub({
        dispatchStatus: 403,
        listDate: "Fri, 21 Aug 2026 03:00:00 GMT",
        runPages: [
          [stale],
          [
            mintRun(identity.recipient, {
              id: 2,
              created_at: "2026-08-21T03:00:01Z",
            }),
            stale,
          ],
        ],
        artifacts: [],
        zip: published.zip,
      });
      const inner = deps.fetchImpl;
      deps.fetchImpl = ((input: URL | RequestInfo, init?: RequestInit) => {
        const url = String(input);
        if (url.includes("/runs/2/artifacts")) {
          return Promise.resolve(
            new Response(JSON.stringify({ artifacts: published.artifacts }), {
              status: 200,
            }),
          );
        }
        return inner(input, init);
      }) as typeof fetch;

      expect(await setupCommand(deps)).toBe(0);
      // The stale run is examined on the first round, which is what
      // fixes the clock, and left alone on every round after it.
      expect(
        urls.filter((line) => line.includes("/runs/1/artifacts")).length,
      ).toBe(1);
    });
  });

  describe("an install in the legacy directory", () => {
    const MARKER = "# common-fabric test-records reporting key";
    const legacyLine = 'export CF_TEST_RECORDS_KEY_FILE="$HOME/common-fabric/' +
      'test-records-key.json"';
    const sharedLine = 'export CF_TEST_RECORDS_KEY_FILE="$HOME/commonfabric/' +
      'test-records-key.json"';

    /** A workstation set up while the key tool used the legacy directory. */
    async function legacyInstall(): Promise<KeyDeliveryIdentity> {
      const identity = await generateIdentity();
      const legacy = join(home, "common-fabric");
      await Deno.mkdir(legacy, { recursive: true });
      await Deno.writeTextFile(
        join(legacy, "test-records-identity.json"),
        JSON.stringify(identity),
      );
      await Deno.writeTextFile(
        join(legacy, "test-records-key.json"),
        KEY_TEXT,
        { mode: 0o600 },
      );
      withStub({});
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
            CF_TEST_RECORDS_KEY_FILE: join(legacy, "test-records-key.json"),
          },
        }),
      );
      return identity;
    }

    it("moves into the shared directory, exports and all", async () => {
      await legacyInstall();

      expect(await setupCommand(deps)).toBe(0);

      const shared = join(home, "commonfabric");
      expect(
        await Deno.readTextFile(join(shared, "test-records-key.json")),
      ).toBe(KEY_TEXT);
      expect(
        (await Deno.stat(join(shared, "test-records-key.json"))).mode! & 0o777,
      ).toBe(0o600);
      // The identity an earlier version kept beside the key is that key's,
      // and goes.
      for (
        const name of [
          "test-records-identity.json",
          "test-records-pending-identity.json",
        ]
      ) {
        await expect(Deno.stat(join(shared, name))).rejects.toThrow(
          Deno.errors.NotFound,
        );
      }
      await expect(Deno.stat(join(home, "common-fabric"))).rejects.toThrow(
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
          CF_TEST_RECORDS_KEY_FILE: join(shared, "test-records-key.json"),
        },
      });
      // The key that moved is the one that works; nothing was minted.
      expect(urls.some((line) => line.includes("/dispatches"))).toBe(false);
    });

    it("is taken back by uninstall", async () => {
      await legacyInstall();

      expect(await uninstallCommand(deps)).toBe(0);

      expect(await Deno.readTextFile(join(home, ".zshenv"))).toBe(
        "alias l=ls\n",
      );
      expect(
        JSON.parse(
          await Deno.readTextFile(join(home, ".claude", "settings.json")),
        ),
      ).toEqual({});
      await expect(Deno.stat(join(home, "common-fabric"))).rejects.toThrow(
        Deno.errors.NotFound,
      );
      await expect(Deno.stat(join(home, "commonfabric"))).rejects.toThrow(
        Deno.errors.NotFound,
      );
    });

    it("leaves a file the shared directory already has", async () => {
      await legacyInstall();
      const shared = join(home, "commonfabric");
      await Deno.mkdir(shared, { recursive: true });
      await Deno.writeTextFile(
        join(shared, "test-records-key.json"),
        OTHER_KEY_TEXT,
      );

      await requestCommand(deps);

      expect(
        await Deno.readTextFile(join(shared, "test-records-key.json")),
      ).toBe(OTHER_KEY_TEXT);
      expect(
        await Deno.readTextFile(
          join(home, "common-fabric", "test-records-key.json"),
        ),
      ).toBe(KEY_TEXT);
      // What the tool exported names the shared key, which setup checks.
      expect(await Deno.readTextFile(join(home, ".zshenv"))).toBe(
        `alias l=ls\n\n${MARKER}\n${sharedLine}\n`,
      );
    });

    it("takes up the shared directory's identity before the legacy one", async () => {
      const older = await legacyInstall();
      await Deno.remove(join(home, "common-fabric", "test-records-key.json"));
      const newer = await storeIdentity(true);
      const said: string[] = [];
      const log = console.log;
      console.log = (line: string) => said.push(line);
      try {
        await requestCommand(deps);
      } finally {
        console.log = log;
      }
      expect(said).toContain(`Recipient: ${newer.recipient}`);
      expect(said).not.toContain(`Recipient: ${older.recipient}`);

      // Neither private key outlasts uninstall.
      expect(await uninstallCommand(deps)).toBe(0);
      for (const dir of ["common-fabric", "commonfabric"]) {
        await expect(Deno.stat(join(home, dir))).rejects.toThrow(
          Deno.errors.NotFound,
        );
      }
    });

    it("takes back keys in both directories on uninstall", async () => {
      await legacyInstall();
      const shared = join(home, "commonfabric");
      await Deno.mkdir(shared, { recursive: true });
      await Deno.writeTextFile(
        join(shared, "test-records-key.json"),
        OTHER_KEY_TEXT,
      );

      expect(await uninstallCommand(deps)).toBe(0);

      expect(await Deno.readTextFile(join(home, ".zshenv"))).toBe(
        "alias l=ls\n",
      );
      await expect(Deno.stat(join(home, "common-fabric"))).rejects.toThrow(
        Deno.errors.NotFound,
      );
      await expect(Deno.stat(shared)).rejects.toThrow(Deno.errors.NotFound);
    });

    it("finishes a move whose files went but whose exports did not", async () => {
      await legacyInstall();
      const shared = join(home, "commonfabric");
      await Deno.mkdir(shared, { recursive: true });
      for (
        const name of ["test-records-key.json", "test-records-identity.json"]
      ) {
        await Deno.rename(
          join(home, "common-fabric", name),
          join(shared, name),
        );
      }
      await Deno.remove(join(home, "common-fabric"));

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
          CF_TEST_RECORDS_KEY_FILE: join(shared, "test-records-key.json"),
        },
      });
    });

    it("moves out of the legacy directory under a plain home", async () => {
      const identity = await generateIdentity();
      const legacy = join(home, ".config", "common-fabric");
      await Deno.mkdir(legacy, { recursive: true });
      await Deno.writeTextFile(
        join(legacy, "test-records-identity.json"),
        JSON.stringify(identity),
      );
      const published = await delivery(identity);
      withStub({ runPages: [[mintRun(identity.recipient)]], ...published });
      deps.env = (name) => name === "HOME" ? home : undefined;

      expect(await collectCommand(deps)).toBe(0);

      // The moved identity opened the delivery, and installing its key
      // used it up.
      const shared = join(home, ".config", "commonfabric");
      expect(
        await Deno.readTextFile(join(shared, "test-records-key.json")),
      ).toBe(KEY_TEXT);
      await expect(
        Deno.stat(join(shared, "test-records-pending-identity.json")),
      ).rejects.toThrow(Deno.errors.NotFound);
      await expect(Deno.stat(legacy)).rejects.toThrow(Deno.errors.NotFound);
    });

    it("finishes a move stopped between the link and the removal", async () => {
      await legacyInstall();
      const shared = join(home, "commonfabric");
      await Deno.mkdir(shared);
      await Deno.link(
        join(home, "common-fabric", "test-records-key.json"),
        join(shared, "test-records-key.json"),
      );

      await requestCommand(deps);

      expect(
        await Deno.readTextFile(join(shared, "test-records-key.json")),
      ).toBe(KEY_TEXT);
      await expect(Deno.stat(join(home, "common-fabric"))).rejects.toThrow(
        Deno.errors.NotFound,
      );
    });

    it("keeps a legacy key a link in the shared directory points at", async () => {
      await legacyInstall();
      const shared = join(home, "commonfabric");
      const legacyKey = join(home, "common-fabric", "test-records-key.json");
      await Deno.mkdir(shared);
      await Deno.symlink(legacyKey, join(shared, "test-records-key.json"));

      await requestCommand(deps);

      expect(await Deno.readTextFile(legacyKey)).toBe(KEY_TEXT);
      expect(
        await Deno.readTextFile(join(shared, "test-records-key.json")),
      ).toBe(KEY_TEXT);
    });

    it("reports a move whose old name cannot be removed", async () => {
      await legacyInstall();
      const legacy = join(home, "common-fabric");
      await Deno.chmod(legacy, 0o500);
      try {
        await expect(requestCommand(deps)).rejects.toThrow(
          `Cannot move ${join(legacy, "test-records-key.json")}`,
        );
      } finally {
        await Deno.chmod(legacy, 0o700);
      }

      // The next run finds both names on one file and finishes the move.
      await requestCommand(deps);
      await expect(Deno.stat(legacy)).rejects.toThrow(Deno.errors.NotFound);
      expect(
        await Deno.readTextFile(
          join(home, "commonfabric", "test-records-key.json"),
        ),
      ).toBe(KEY_TEXT);
    });

    it("stops, leaving the install where it was, when a move fails", async () => {
      await legacyInstall();
      const shared = join(home, "commonfabric");
      await Deno.mkdir(shared, { mode: 0o500 });
      try {
        await expect(requestCommand(deps)).rejects.toThrow(
          `Cannot move ${join(home, "common-fabric", "test-records-key.json")}`,
        );
      } finally {
        await Deno.chmod(shared, 0o700);
      }

      expect(
        await Deno.readTextFile(
          join(home, "common-fabric", "test-records-key.json"),
        ),
      ).toBe(KEY_TEXT);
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
      withStub({});
      deps.env = (name) => {
        if (name === "XDG_CONFIG_HOME" || name === "HOME") return home;
        if (name === "SHELL") return "/bin/zsh";
        return undefined;
      };

      await requestCommand(deps);

      await expect(Deno.stat(join(home, ".zshenv"))).rejects.toThrow(
        Deno.errors.NotFound,
      );
      await expect(Deno.stat(join(home, "common-fabric"))).rejects.toThrow(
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
      const wiring = defaultDeps();
      expect(wiring.env).toBe(Deno.env.get);
      expect(wiring.fetchImpl).toBe(fetch);
      expect(typeof wiring.githubTokens).toBe("function");
      expect(typeof wiring.pause).toBe("function");
    });

    it("pauses for one five-second polling interval", async () => {
      const waited: number[] = [];
      const wiring = defaultDeps((ms) => {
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

  describe("INTERRUPT_NOTICE", () => {
    it("says how to pick the key up again", () => {
      expect(INTERRUPT_NOTICE).toContain("deno task test-records-key setup");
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
        watchForInterrupt(signals, (code) => {
          exits.push(code);
          throw new Error("exited");
        });
        expect(() => held.handler?.()).toThrow("exited");
      } finally {
        console.log = log;
      }
      expect(printed).toEqual([INTERRUPT_NOTICE]);
      expect(exits).toEqual([130]);
    });

    it("returns the call that takes its listener back off", () => {
      const { held, signals } = heldSignals();
      const stop = watchForInterrupt(signals, () => {
        throw new Error("nothing interrupted");
      });
      expect(held.handler).toBeDefined();
      stop();
      expect(held.handler).toBeUndefined();
    });

    it("returns a call that does nothing where the platform delivers no interrupt", () => {
      const stop = watchForInterrupt({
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
      const identity = await storeIdentity();
      await Deno.writeTextFile(
        join(home, "commonfabric", "test-records-key.json"),
        KEY_TEXT,
      );
      const published = await delivery(identity);
      withStub({ runPages: [[mintRun(identity.recipient)]], ...published });
      const inner = deps.env;
      deps.env = (name) => {
        if (name === "HOME") return home;
        if (name === "SHELL") return "/bin/zsh";
        return inner(name);
      };
      await collectCommand(deps);
      await Deno.writeTextFile(
        join(home, ".zshenv"),
        "alias l=ls\n\n# common-fabric test-records reporting key\n" +
          'export CF_TEST_RECORDS_KEY_FILE="$HOME/commonfabric/' +
          'test-records-key.json"\n',
      );
      return join(home, ".zshenv");
    }

    it("removes the key, the identity, and the export", async () => {
      const profile = await installed();

      const said: string[] = [];
      const log = console.log;
      console.log = (line: string) => said.push(line);
      try {
        expect(await uninstallCommand(deps)).toBe(0);
      } finally {
        console.log = log;
      }
      expect(said.join("\n")).toContain("Test runs here record nothing.");

      await expect(
        Deno.stat(join(home, "commonfabric", "test-records-key.json")),
      ).rejects.toThrow();
      await expect(
        Deno.stat(
          join(home, "commonfabric", "test-records-pending-identity.json"),
        ),
      ).rejects.toThrow();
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
              "commonfabric",
              "test-records-key.json",
            ),
          },
        }),
      );

      expect(await uninstallCommand(deps)).toBe(0);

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

      expect(await uninstallCommand(deps)).toBe(0);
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

      expect(await uninstallCommand(deps)).toBe(0);
      expect(
        await Deno.readTextFile(join(home, ".claude", "settings.json")),
      ).toBe("{ not json");
    });

    it("removes the identities of both this version and an earlier one", async () => {
      // A checkout of each can be in use on one machine.
      await storeIdentity();
      await storeIdentity(true);
      withStub({});

      expect(await uninstallCommand(deps)).toBe(0);
      await expect(Deno.stat(join(home, "commonfabric"))).rejects.toThrow(
        Deno.errors.NotFound,
      );
    });

    it("leaves the directory when something else is in it", async () => {
      await installed();
      await Deno.writeTextFile(
        join(home, "commonfabric", "something-else.json"),
        "{}",
      );

      expect(await uninstallCommand(deps)).toBe(0);
      expect(
        await Deno.readTextFile(
          join(home, "commonfabric", "something-else.json"),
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
        (await Deno.stat(join(home, "commonfabric", "test-records-key.json")))
          .isFile,
      ).toBe(true);
    });

    it("says which file it could not remove", async () => {
      withStub({});
      // A directory where the key file goes is not something a delete
      // of the key file can take away.
      await Deno.mkdir(
        join(home, "commonfabric", "test-records-key.json", "inside"),
        { recursive: true },
      );

      await expect(uninstallCommand(deps)).rejects.toThrow("Cannot remove");
    });

    it("says so when there was nothing to remove", async () => {
      withStub({});
      expect(await uninstallCommand(deps)).toBe(0);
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
        expect(await uninstallCommand(deps)).toBe(0);
      } finally {
        console.log = log;
      }

      const report = said.join("\n");
      expect(report).toContain("What this tool could take back is gone.");
      expect(report).not.toContain("Test runs here record nothing.");
    });

    it("keeps an export the tool did not write", async () => {
      withStub({});
      const inner = deps.env;
      deps.env = (name) => {
        if (name === "HOME") return home;
        if (name === "SHELL") return "/bin/zsh";
        return inner(name);
      };
      const line = `export CF_TEST_RECORDS_KEY_FILE="/elsewhere.json"\n`;
      await Deno.writeTextFile(join(home, ".zshenv"), line);

      expect(await uninstallCommand(deps)).toBe(0);
      expect(await Deno.readTextFile(join(home, ".zshenv"))).toBe(line);
    });

    it("leaves spools of records that were never shipped", async () => {
      await installed();
      const spools = join(home, "spools");
      await Deno.mkdir(join(spools, "run-1"), { recursive: true });
      const inner = deps.env;
      deps.env = (name) =>
        name === "CF_TEST_RECORDS_SPOOL_ROOT" ? spools : inner(name);

      expect(await uninstallCommand(deps)).toBe(0);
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

  describe("runCli()", () => {
    it("returns 2 and prints usage for a command it does not have", async () => {
      withStub({});
      expect(await runCli(["wat"], deps)).toBe(2);
      expect(await runCli([], deps)).toBe(2);
    });

    it("returns 2 for an argument the command does not take", async () => {
      withStub({});
      expect(await runCli(["setup", "--wat"], deps)).toBe(2);
      expect(await runCli(["request", "--wat"], deps)).toBe(2);
      expect(await runCli(["collect", "--wat"], deps)).toBe(2);
      expect(await runCli(["uninstall", "--wat"], deps)).toBe(2);
    });

    it("runs uninstall", async () => {
      withStub({});
      expect(await runCli(["uninstall"], deps)).toBe(0);
    });

    it("returns 1 and reports a failure a person can hit", async () => {
      withStub({});
      expect(await runCli(["collect"], deps)).toBe(1);
    });

    it("returns what the command it ran returned", async () => {
      const identity = await storeIdentity();
      const published = await delivery(identity);
      withStub({ runPages: [[mintRun(identity.recipient)]], ...published });

      expect(await runCli(["setup"], deps)).toBe(0);
      expect(await runCli(["request"], deps)).toBe(0);
    });

    it("lets a fault in the tool keep its stack", async () => {
      await storeIdentity();
      withStub({});
      deps.githubTokens = () => Promise.reject(new RangeError("bug"));

      await expect(runCli(["collect"], deps)).rejects.toThrow(RangeError);
    });
  });

  describe("the command-line entry point", () => {
    const root = fromFileUrl(new URL("..", import.meta.url));
    const script = fromFileUrl(
      new URL("./test-records-key.ts", import.meta.url),
    );

    async function runScript(args: string[]) {
      const { code, stdout, stderr } = await runDenoCommandWithTemporaryLock({
        root,
        args: (lock) => [
          "run",
          "--config",
          join(root, "deno.jsonc"),
          "--lock",
          lock,
          script,
          ...args,
        ],
      });
      const decoder = new TextDecoder();
      return {
        code,
        stdout: decoder.decode(stdout),
        stderr: decoder.decode(stderr),
      };
    }

    it("exits with the status runCli returns for its arguments", async () => {
      const { code, stdout, stderr } = await runScript(["wat"]);
      expect(code).toBe(2);
      expect(stdout).toBe("");
      expect(stderr).toContain(
        "usage: deno task test-records-key <setup [--rotate] [--everywhere]|request|collect|uninstall>",
      );
    });
  });
});
