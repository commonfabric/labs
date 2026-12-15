import { expect } from "@std/expect";
import { decodeBase64, encodeBase64 } from "@std/encoding/base64";
// deno-lint-ignore no-external-import
import { createHash, X509Certificate } from "node:crypto";

import {
  displayNameFor,
  ensurePersonFolder,
  ensureServiceAccount,
  isAccountNotVisible,
  isGitHubUsername,
  KEYS_PER_ACCOUNT,
  readCertificate,
  registerKey,
  runMint,
  usernameOfDisplayName,
} from "./test-records-mint.ts";
import { accountEmailFor } from "@commonfabric/ci/personal-key";
import { keyIdOf, makeMachineKey } from "@commonfabric/ci/records-certificate";
import { LABS_KEY_NAMES, LABS_STORE } from "./test-records-config.ts";
import { describe, it } from "@commonfabric/test-support/test";

/** A certificate a person's machine made for octocat, and its key's id. */
const MADE = new Date("2026-12-15T00:00:00Z");
const { certificate: CERTIFICATE } = makeMachineKey("octocat", MADE);
const CERTIFICATE_TEXT = encodeBase64(CERTIFICATE);
const KEY_ID = keyIdOf(CERTIFICATE);

/** A certificate of a P-256 key that names octocat. */
const EC_CERTIFICATE =
  "MIIBWTCCAQCgAwIBAgIUCcIoG6MF1ingXTJoQelXpGxc4WswCgYIKoZIzj0EAwIwEjEQMA4G" +
  "A1UEAwwHb2N0b2NhdDAgFw0yNjEyMTMwODMyMDhaGA8yMTI2MTExOTA4MzIwOFowEjEQMA4G" +
  "A1UEAwwHb2N0b2NhdDBZMBMGByqGSM49AgEGCCqGSM49AwEHA0IABONXwMQhrANr/efzw0Wk" +
  "Djnhdya8ETB3o6V8rUT+qBL4qRVJaDcS/7ikfEx5xN+/1nCBnNXCAdLkfq5YT+HnteCjMjAw" +
  "MB0GA1UdDgQWBBSc0dYSvNs0l5EZ6uZJzgVpkltInDAPBgNVHRMBAf8EBTADAQH/MAoGCCqG" +
  "SM49BAMCA0cAMEQCIAzx+aR3TnfrmHr0aibrlOXwa4k7coNaTolaq/qzLoxEAiAwA1bIil3k" +
  "TXRb+LzWt1pzKgZH3q1iEhMxz9Ao9SVbww==";

/** A certificate of a 1024-bit RSA key that names octocat. */
const SHORT_RSA_CERTIFICATE =
  "MIIB4TCCAUqgAwIBAgIUJEgQ7jQQCcYENrov0hcFclgBWYowDQYJKoZIhvcNAQELBQAwEjEQ" +
  "MA4GA1UEAwwHb2N0b2NhdDAgFw0yNjEyMTMwODMyMDhaGA8yMTI2MTExOTA4MzIwOFowEjEQ" +
  "MA4GA1UEAwwHb2N0b2NhdDCBnzANBgkqhkiG9w0BAQEFAAOBjQAwgYkCgYEAxBXukhyhfwny" +
  "qXP0uDo7rjCKg7iEsR/tlEYs3HCGcYIBtqyQuyqako/V1Vx/igrnQP32pBRJNxHCUuMjPZsn" +
  "B0DTZKUGUkVdzkWH4iL2pnvIcn2wMTpirGfrPBlXWwjnNjJXMPnYPC6F7NSXLr19U7+z75em" +
  "f5GGAVCzmowZrgUCAwEAAaMyMDAwHQYDVR0OBBYEFKnrO+BWLsy0Rdig+1we9ckrvT6ZMA8G" +
  "A1UdEwEB/wQFMAMBAf8wDQYJKoZIhvcNAQELBQADgYEAwBvQb8Yz90uH1pzypnsh7b+Hrafo" +
  "UDFGBvRFOXOr2Zhav8pLqHuiCGktpKo1xTgO50rX5vPYruvaNb+uXoHFoenkvQGLUApMANhJ" +
  "Jc7xKG3aO/SYrl8whWsBs3f7R3Vp6PqFEpZkPNEYzXYC220LYlttMyqrQvD7EhkY8o94Tmg=";

/** What IAM says of octocat's account. */
const OCTOCATS = { displayName: displayNameFor("octocat") };

/** A wait for a test in which every account is already visible. */
function noWait(): Promise<void> {
  return Promise.reject(new Error("no wait expected"));
}

function sequenceFetch(
  responses: { status: number; json?: unknown }[],
  log: { method: string; url: string; body?: string }[],
): typeof fetch {
  let index = 0;
  return ((input: URL | RequestInfo, init?: RequestInit) => {
    const entry: { method: string; url: string; body?: string } = {
      method: init?.method ?? "GET",
      url: String(input),
    };
    if (typeof init?.body === "string") entry.body = init.body;
    log.push(entry);
    const response = responses[index++] ?? { status: 500 };
    return Promise.resolve(
      new Response(JSON.stringify(response.json ?? {}), {
        status: response.status,
      }),
    );
  }) as typeof fetch;
}

describe("test-records-mint", () => {
  describe("isGitHubUsername()", () => {
    it("returns true for ordinary logins", () => {
      expect(isGitHubUsername("octocat")).toBe(true);
      expect(isGitHubUsername("a")).toBe(true);
      expect(isGitHubUsername("hyphen-ated-9")).toBe(true);
    });

    it("returns false for malformed logins", () => {
      expect(isGitHubUsername("")).toBe(false);
      expect(isGitHubUsername("-leading")).toBe(false);
      expect(isGitHubUsername("trailing-")).toBe(false);
      expect(isGitHubUsername("dou--ble")).toBe(false);
      expect(isGitHubUsername("a".repeat(40))).toBe(false);
      expect(isGitHubUsername("has space")).toBe(false);
    });
  });

  describe("usernameOfDisplayName()", () => {
    it("round-trips through displayNameFor()", () => {
      expect(usernameOfDisplayName(displayNameFor("Octocat"))).toBe("Octocat");
    });

    it("returns undefined for other display names", () => {
      expect(usernameOfDisplayName("Dashboard reader")).toBeUndefined();
    });
  });

  describe("ensureServiceAccount()", () => {
    it("creates the account when it does not exist", async () => {
      const log: { method: string; url: string; body?: string }[] = [];
      const email = await ensureServiceAccount({
        token: "t",
        awaitVisibility: noWait,
        fetchImpl: sequenceFetch(
          [{ status: 404 }, { status: 200, json: {} }],
          log,
        ),
      }, "octocat");
      expect(email).toBe(
        "test-records-gh-octocat@cf-test-record-keys.iam.gserviceaccount.com",
      );
      expect(log.length).toBe(2);
      expect(log[1]?.method).toBe("POST");
      expect(log[1]?.body).toContain('"accountId":"test-records-gh-octocat"');
      expect(log[1]?.body).toContain("Test records key holder: octocat");
    });

    it("re-enables a disabled account", async () => {
      const log: { method: string; url: string; body?: string }[] = [];
      await ensureServiceAccount({
        token: "t",
        awaitVisibility: noWait,
        fetchImpl: sequenceFetch(
          [{ status: 200, json: { ...OCTOCATS, disabled: true } }, {
            status: 200,
            json: {},
          }],
          log,
        ),
      }, "octocat");
      expect(log[1]?.url).toContain(":enable");
    });

    it("leaves an enabled account untouched", async () => {
      const log: { method: string; url: string; body?: string }[] = [];
      await ensureServiceAccount({
        token: "t",
        awaitVisibility: noWait,
        fetchImpl: sequenceFetch([{ status: 200, json: OCTOCATS }], log),
      }, "octocat");
      expect(log.length).toBe(1);
    });

    it("throws for an account created for another username", async () => {
      // The shortened form of a long username is itself a username.
      expect(await accountEmailFor(LABS_KEY_NAMES, "averylongusername1")).toBe(
        await accountEmailFor(LABS_KEY_NAMES, "averylo-bae242"),
      );
      for (
        const [json, holder] of [
          [
            { displayName: displayNameFor("averylongusername1") },
            "averylongusername1",
          ],
          [{}, "nobody named"],
        ] as const
      ) {
        const log: { method: string; url: string; body?: string }[] = [];
        await expect(ensureServiceAccount({
          token: "t",
          awaitVisibility: noWait,
          fetchImpl: sequenceFetch([{
            status: 200,
            json: { ...json, disabled: true },
          }], log),
        }, "averylo-bae242")).rejects.toThrow(
          `is the account of ${holder}, not averylo-bae242`,
        );
        expect(log).toHaveLength(1);
      }
    });
  });

  describe("ensurePersonFolder()", () => {
    it("creates the folder and adds the create-only grant", async () => {
      const log: { method: string; url: string; body?: string }[] = [];
      await ensurePersonFolder(
        {
          token: "t",
          awaitVisibility: noWait,
          fetchImpl: sequenceFetch([
            { status: 200, json: {} },
            { status: 200, json: { bindings: [], etag: "e1" } },
            { status: 200, json: {} },
          ], log),
        },
        "cf-ci-metadata",
        "labs/test-records",
        "octocat",
        "sa@example.iam.gserviceaccount.com",
      );
      expect(log[0]?.body).toContain(
        '"name":"labs/test-records/submissions/local/octocat/"',
      );
      expect(log[2]?.method).toBe("PUT");
      expect(log[2]?.body).toContain("roles/storage.objectCreator");
      expect(log[2]?.body).toContain(
        "serviceAccount:sa@example.iam.gserviceaccount.com",
      );
    });

    it("adds the account to a grant that names other accounts", async () => {
      const log: { method: string; url: string; body?: string }[] = [];
      await ensurePersonFolder(
        {
          token: "t",
          awaitVisibility: noWait,
          fetchImpl: sequenceFetch([
            { status: 409 },
            {
              status: 200,
              json: {
                bindings: [{
                  role: "roles/storage.objectCreator",
                  members: [
                    "serviceAccount:other@example.iam.gserviceaccount.com",
                  ],
                }],
                etag: "e1",
              },
            },
            { status: 200, json: {} },
          ], log),
        },
        "cf-ci-metadata",
        "labs/test-records",
        "octocat",
        "sa@example.iam.gserviceaccount.com",
      );
      expect(log[2]?.method).toBe("PUT");
      expect(JSON.parse(log[2]!.body!).bindings).toEqual([{
        role: "roles/storage.objectCreator",
        members: [
          "serviceAccount:other@example.iam.gserviceaccount.com",
          "serviceAccount:sa@example.iam.gserviceaccount.com",
        ],
      }]);
    });

    it("treats an existing folder and grant as done", async () => {
      const log: { method: string; url: string; body?: string }[] = [];
      await ensurePersonFolder(
        {
          token: "t",
          awaitVisibility: noWait,
          fetchImpl: sequenceFetch([
            { status: 409 },
            {
              status: 200,
              json: {
                bindings: [{
                  role: "roles/storage.objectCreator",
                  members: ["serviceAccount:sa@x"],
                }],
                etag: "e1",
              },
            },
          ], log),
        },
        "cf-ci-metadata",
        "labs/test-records",
        "octocat",
        "sa@x",
      );
      expect(log.length).toBe(2);
    });

    it("grants once the account has reached Cloud Storage", async () => {
      const log: { method: string; url: string; body?: string }[] = [];
      let waits = 0;
      await ensurePersonFolder(
        {
          token: "t",
          fetchImpl: sequenceFetch([
            { status: 200, json: {} },
            { status: 200, json: { bindings: [], etag: "e1" } },
            {
              status: 400,
              json: {
                error: {
                  code: 400,
                  message: "Service account sa@x does not exist.",
                },
              },
            },
            { status: 200, json: {} },
          ], log),
          awaitVisibility: () => {
            waits++;
            return Promise.resolve();
          },
        },
        "cf-ci-metadata",
        "labs/test-records",
        "octocat",
        "sa@x",
      );
      expect(waits).toBe(1);
      expect(log.length).toBe(4);
      expect(log[3]?.method).toBe("PUT");
    });

    it("throws for a grant refused on any other ground", async () => {
      const log: { method: string; url: string; body?: string }[] = [];
      await expect(ensurePersonFolder(
        {
          token: "t",
          fetchImpl: sequenceFetch([
            { status: 200, json: {} },
            { status: 200, json: { bindings: [], etag: "e1" } },
            { status: 403, json: { error: { message: "forbidden" } } },
          ], log),
          awaitVisibility: () => {
            throw new Error("no wait expected");
          },
        },
        "cf-ci-metadata",
        "labs/test-records",
        "octocat",
        "sa@x",
      )).rejects.toThrow("granting roles/storage.objectCreator");
    });
  });

  describe("isAccountNotVisible()", () => {
    it("returns true for a create the service has not seen yet", () => {
      expect(isAccountNotVisible(
        400,
        { error: { message: "Service account sa@x does not exist." } },
        "sa@x",
      )).toBe(true);
      expect(isAccountNotVisible(404, "sa@x does not exist", "sa@x"))
        .toBe(true);
    });

    it("returns false for any other refusal", () => {
      expect(isAccountNotVisible(403, { error: { message: "no" } }, "sa@x"))
        .toBe(false);
      expect(isAccountNotVisible(
        400,
        { error: { message: "Service account other@x does not exist." } },
        "sa@x",
      )).toBe(false);
      expect(isAccountNotVisible(
        400,
        { error: { message: "Role roles/storage.objectCreator is not valid" } },
        "sa@x",
      )).toBe(false);
    });
  });

  describe("registerKey()", () => {
    const named = (id: string) => `projects/p/serviceAccounts/sa@x/keys/${id}`;
    const uploaded = { status: 200, json: { name: named(KEY_ID) } };

    it("uploads the certificate in PEM and returns the key's id", async () => {
      const log: { method: string; url: string; body?: string }[] = [];
      const id = await registerKey(
        {
          token: "t",
          awaitVisibility: noWait,
          fetchImpl: sequenceFetch([
            { status: 200, json: { keys: [] } },
            uploaded,
          ], log),
        },
        "sa@x",
        CERTIFICATE,
        "all",
      );
      expect(id).toBe(KEY_ID);
      expect(log[0]?.url).toContain("keyTypes=USER_MANAGED");
      expect(log[1]?.url).toMatch(/\/serviceAccounts\/sa@x\/keys:upload$/);
      const sent = new TextDecoder().decode(
        decodeBase64(JSON.parse(log[1]!.body!).publicKeyData),
      );
      expect(sent).toMatch(/^-----BEGIN CERTIFICATE-----\n/);
      expect(sent.replace(/-----[A-Z ]+-----|\n/g, "")).toBe(CERTIFICATE_TEXT);
      // Google names an uploaded key by the SHA-1 of the text uploaded.
      expect(createHash("sha1").update(sent).digest("hex")).toBe(KEY_ID);
    });

    describe("what it revokes", () => {
      const ID = "0123456789abcdef0123456789abcdef01234567";

      /** The keys revoked from an account holding `keys`, and the uploads. */
      async function registered(
        keys: { name: string; validAfterTime?: string }[],
        revocation: string,
      ): Promise<{ revoked: string[]; uploads: number; first: string[] }> {
        const log: { method: string; url: string }[] = [];
        await registerKey(
          {
            token: "t",
            awaitVisibility: noWait,
            fetchImpl: ((input: URL | RequestInfo, init?: RequestInit) => {
              const method = init?.method ?? "GET";
              log.push({ method, url: String(input) });
              return Promise.resolve(
                new Response(JSON.stringify(
                  method === "GET" ? { keys } : uploaded.json,
                )),
              );
            }) as typeof fetch,
          },
          "sa@x",
          CERTIFICATE,
          revocation,
        );
        const methods = log.map(({ method }) => method);
        const idOf = ({ url }: { url: string }) => url.split("/keys/")[1]!;
        const upload = methods.indexOf("POST");
        return {
          revoked: log.filter(({ method }) => method === "DELETE").map(idOf),
          uploads: methods.filter((method) => method === "POST").length,
          // What went before the new key was added, to make room for it.
          first: upload === -1 ? [] : log.slice(0, upload)
            .filter(({ method }) => method === "DELETE").map(idOf),
        };
      }

      const key = (id: string, at = "2026-12-01T00:00:00Z") => ({
        name: named(id),
        validAfterTime: at,
      });

      it("revokes only the key the machine is replacing", async () => {
        expect(await registered([key("other"), key(ID)], ID))
          .toEqual({ revoked: [ID], uploads: 1, first: [] });
      });

      it("spares keys made after the one that asks for all to go", async () => {
        const keys = [key("before"), key("after", "2026-12-15T00:00:01Z")];
        expect(await registered(keys, "all"))
          .toEqual({ revoked: ["before"], uploads: 1, first: ["before"] });
      });

      it("revokes nothing for a machine with no key", async () => {
        expect(await registered([key("other"), key("another")], "none"))
          .toEqual({ revoked: [], uploads: 1, first: [] });
      });

      it("revokes every key when asked to", async () => {
        // After a leak every key goes before the new one is added.
        expect(await registered([key("other"), key(ID)], "all"))
          .toEqual({
            revoked: ["other", ID],
            uploads: 1,
            first: ["other", ID],
          });
      });

      it("does not add a key the account holds a second time", async () => {
        const keys = [
          key(KEY_ID),
          key("before"),
          key("since", "2026-12-15T00:00:01Z"),
        ];
        // After a leak, a key held shows the rest went before it was
        // added, and a key made since is not to go.
        expect(await registered(keys, "all"))
          .toEqual({ revoked: [], uploads: 0, first: [] });
        expect(await registered(keys, "none"))
          .toEqual({ revoked: [], uploads: 0, first: [] });
        expect(await registered(keys, "since"))
          .toEqual({ revoked: ["since"], uploads: 0, first: [] });
      });

      it("makes room in a full account by revoking its oldest keys", async () => {
        const full = Array.from(
          { length: KEYS_PER_ACCOUNT },
          (_, index) =>
            key(`k${index}`, `2026-12-${String(20 - index).padStart(2, "0")}`),
        );
        // The oldest is the last listed; the one being replaced goes
        // instead of it, which is room enough.
        expect(await registered(full, "none")).toEqual({
          revoked: [`k${KEYS_PER_ACCOUNT - 1}`],
          uploads: 1,
          first: [`k${KEYS_PER_ACCOUNT - 1}`],
        });
        expect(await registered(full, "k3"))
          .toEqual({ revoked: ["k3"], uploads: 1, first: ["k3"] });
      });
    });

    it("fails, keeping the key replaced, when the new one cannot be added", async () => {
      const log: { method: string; url: string; body?: string }[] = [];
      await expect(registerKey(
        {
          token: "t",
          awaitVisibility: noWait,
          fetchImpl: sequenceFetch([
            {
              status: 200,
              json: {
                keys: [{
                  name: named("old"),
                  validAfterTime: "2026-12-01T00:00:00Z",
                }],
              },
            },
            { status: 500 },
          ], log),
        },
        "sa@x",
        CERTIFICATE,
        "old",
      )).rejects.toThrow("uploading a key");
      expect(log.some((entry) => entry.method === "DELETE")).toBe(false);
    });

    it("fails once the new key is added when an old one cannot be revoked", async () => {
      for (
        const [status, message] of [
          [500, "revoking"],
          [403, "iam.serviceAccountKeys.delete"],
        ] as const
      ) {
        const log: { method: string; url: string; body?: string }[] = [];
        await expect(registerKey(
          {
            token: "t",
            awaitVisibility: noWait,
            fetchImpl: sequenceFetch([
              {
                status: 200,
                json: {
                  keys: [{
                    name: named("old"),
                    validAfterTime: "2026-12-01T00:00:00Z",
                  }],
                },
              },
              uploaded,
              { status },
            ], log),
          },
          "sa@x",
          CERTIFICATE,
          "old",
        )).rejects.toThrow(message);
        expect(log.map(({ method }) => method)).toEqual([
          "GET",
          "POST",
          "DELETE",
        ]);
      }
    });

    it("adds nothing after a leak when a key cannot be revoked", async () => {
      const log: { method: string; url: string; body?: string }[] = [];
      await expect(registerKey(
        {
          token: "t",
          awaitVisibility: noWait,
          fetchImpl: sequenceFetch([
            {
              status: 200,
              json: {
                keys: [{
                  name: named("old"),
                  validAfterTime: "2026-12-01T00:00:00Z",
                }],
              },
            },
            { status: 500 },
          ], log),
        },
        "sa@x",
        CERTIFICATE,
        "all",
      )).rejects.toThrow("revoking");
      expect(log.map(({ method }) => method)).toEqual(["GET", "DELETE"]);
    });

    it("waits for the account to reach key upload", async () => {
      const log: { method: string; url: string; body?: string }[] = [];
      let waits = 0;
      const id = await registerKey(
        {
          token: "t",
          fetchImpl: sequenceFetch([
            { status: 200, json: { keys: [] } },
            {
              status: 404,
              json: {
                error: {
                  code: 404,
                  message:
                    "Service account projects/p/serviceAccounts/sa@x does not exist.",
                  status: "NOT_FOUND",
                },
              },
            },
            uploaded,
          ], log),
          awaitVisibility: () => {
            waits++;
            return Promise.resolve();
          },
        },
        "sa@x",
        CERTIFICATE,
        "all",
      );
      expect(id).toBe(KEY_ID);
      expect(waits).toBe(1);
      expect(log.map((entry) => entry.method)).toEqual(["GET", "POST", "POST"]);
    });

    it("throws for an upload refused on any other ground", async () => {
      for (
        const refusal of [
          {
            status: 404,
            json: { error: { message: "Project p does not exist." } },
          },
          { status: 429 },
        ]
      ) {
        await expect(registerKey(
          {
            token: "t",
            fetchImpl: sequenceFetch([
              { status: 200, json: { keys: [] } },
              refusal,
            ], []),
            awaitVisibility: noWait,
          },
          "sa@x",
          CERTIFICATE,
          "all",
        )).rejects.toThrow("uploading a key");
      }
    });

    it("takes back a key IAM names other than the machine did", async () => {
      const log: { method: string; url: string; body?: string }[] = [];
      const other = named("f".repeat(40));
      await expect(registerKey(
        {
          token: "t",
          awaitVisibility: noWait,
          fetchImpl: sequenceFetch([
            { status: 200, json: { keys: [] } },
            { status: 200, json: { name: other } },
            { status: 200 },
          ], log),
        },
        "sa@x",
        CERTIFICATE,
        "none",
      )).rejects.toThrow("the upload was taken back");
      expect(log.at(-1)).toMatchObject({ method: "DELETE" });
      expect(log.at(-1)?.url).toContain(other);
    });

    it("says so when it could not take the upload back", async () => {
      const other = named("f".repeat(40));
      for (
        const [name, deletion, message] of [
          [other, 500, "so delete that key by hand"],
          [undefined, 200, "without naming the key"],
        ] as const
      ) {
        await expect(registerKey(
          {
            token: "t",
            awaitVisibility: noWait,
            fetchImpl: sequenceFetch([
              { status: 200, json: { keys: [] } },
              { status: 200, json: { name } },
              { status: deletion },
            ], []),
          },
          "sa@x",
          CERTIFICATE,
          "none",
        )).rejects.toThrow(message);
      }
    });

    it("throws when the key listing fails", async () => {
      await expect(registerKey(
        {
          token: "t",
          awaitVisibility: noWait,
          fetchImpl: sequenceFetch([{ status: 500 }], []),
        },
        "sa@x",
        CERTIFICATE,
        "all",
      )).rejects.toThrow("listing the keys");
    });
  });

  describe("readCertificate()", () => {
    const DAMAGED =
      "the certificate input is not a certificate, whole and unaltered";

    it("returns the bytes of a certificate made for the username", () => {
      expect(readCertificate(CERTIFICATE_TEXT, "octocat")).toEqual(CERTIFICATE);
    });

    it("throws for one made for another username", () => {
      expect(() => readCertificate(CERTIFICATE_TEXT, "hubot")).toThrow(
        "the certificate was made for CN=octocat, not CN=hubot",
      );
    });

    it("throws for what is not a certificate", () => {
      for (const text of ["", "cfr1abc", "!", CERTIFICATE_TEXT.slice(0, 400)]) {
        expect(() => readCertificate(text, "octocat")).toThrow(
          DAMAGED,
        );
      }
    });

    it("passes over line breaks and spaces added in copying", () => {
      const wrapped = CERTIFICATE_TEXT.replace(/.{64}/g, "$&\n  ");
      expect(readCertificate(wrapped, "octocat")).toEqual(CERTIFICATE);
    });

    it("throws for more than a certificate, or an altered one", () => {
      const altered = CERTIFICATE.slice();
      altered[altered.length - 1]! ^= 1;
      for (
        const bytes of [
          new Uint8Array([...CERTIFICATE, 0]),
          new TextEncoder().encode(new X509Certificate(CERTIFICATE).toString()),
          altered,
        ]
      ) {
        expect(() => readCertificate(encodeBase64(bytes), "octocat")).toThrow(
          DAMAGED,
        );
      }
    });

    it("throws for a key that is not RSA or is too short", () => {
      for (const text of [EC_CERTIFICATE, SHORT_RSA_CERTIFICATE]) {
        expect(() => readCertificate(text, "octocat")).toThrow(
          "not of an RSA key of 2048 bits or more",
        );
      }
    });
  });

  describe("runMint()", () => {
    /** A whole-run GCP stub: a fresh account and folder, holding `keys`. */
    function mintFetch(log: string[], keys: string[] = []): typeof fetch {
      return ((input: URL | RequestInfo, init?: RequestInit) => {
        const url = String(input);
        const method = init?.method ?? "GET";
        log.push(`${method} ${decodeURIComponent(url)}`);
        const json = url.includes("/keys?keyTypes=USER_MANAGED")
          ? {
            keys: keys.map((id) => ({
              name: `accounts/sa/keys/${id}`,
              validAfterTime: "2026-12-01T00:00:00Z",
            })),
          }
          : url.endsWith("/keys:upload")
          ? { name: `accounts/sa/keys/${KEY_ID}` }
          : url.endsWith("/iam") && method === "GET"
          ? { bindings: [] }
          : {};
        const fresh = /\/serviceAccounts\/[^/]+$/.test(url) && method === "GET";
        return Promise.resolve(
          new Response(JSON.stringify(json), { status: fresh ? 404 : 200 }),
        );
      }) as typeof fetch;
    }

    /** Runs a mint of `CERTIFICATE` with these inputs changed. */
    function mint(
      log: string[],
      inputs: Record<string, string> = {},
      fetchImpl = mintFetch(log, ["laptop", "desktop"]),
      wait: (ms: number) => Promise<void> = noWait,
    ): Promise<void> {
      const env: Record<string, string> = {
        TEST_RECORDS_GCP_TOKEN: "t",
        TEST_RECORDS_BUCKET: "probe-bucket",
        MINT_CERTIFICATE: CERTIFICATE_TEXT,
        MINT_USERNAME: "octocat",
        MINT_REVOKE: "none",
        ...inputs,
      };
      return runMint((name) => env[name], fetchImpl, wait);
    }

    it("provisions the account and registers the key with it", async () => {
      const log: string[] = [];
      await mint(log, { MINT_USERNAME: "OctoCat" });

      // The login is lowercased before it names anything.
      expect(log.some((line) => line.includes("local/octocat/"))).toBe(true);
      expect(log.some((line) => line.includes("OctoCat"))).toBe(false);
      expect(log.at(-1)).toBe(
        "POST https://iam.googleapis.com/v1/projects/cf-test-record-keys/" +
          "serviceAccounts/test-records-gh-octocat@cf-test-record-keys." +
          "iam.gserviceaccount.com/keys:upload",
      );
      // The store is this repository's whatever the environment says.
      expect(log.some((line) => line.includes(`/b/${LABS_STORE.bucket}/`)))
        .toBe(true);
      expect(log.some((line) => line.includes("probe-bucket"))).toBe(false);
    });

    it("waits five seconds for a new account to reach key upload", async () => {
      const log: string[] = [];
      const store = mintFetch(log);
      let refusals = 0;
      const waits: number[] = [];
      await mint(
        log,
        {},
        (input, init) =>
          String(input).endsWith("/keys:upload") && refusals++ === 0
            ? Promise.resolve(
              new Response(
                JSON.stringify(
                  "test-records-gh-octocat@cf-test-record-keys." +
                    "iam.gserviceaccount.com does not exist",
                ),
                { status: 404 },
              ),
            )
            : store(input, init),
        (ms) => {
          waits.push(ms);
          return Promise.resolve();
        },
      );
      expect(waits).toEqual([5_000]);
      expect(log.filter((line) => line.endsWith("/keys:upload")))
        .toHaveLength(1);
    });

    it("revokes what the dispatch asked for, and no more", async () => {
      for (
        const [revoke, gone] of [
          ["none", []],
          ["all", ["laptop", "desktop"]],
        ] as const
      ) {
        const log: string[] = [];
        await mint(log, { MINT_REVOKE: revoke });
        expect(
          log.filter((line) => line.startsWith("DELETE")).map((line) =>
            line.split("/keys/")[1]
          ),
        ).toEqual(gone);
      }
    });

    it("refuses bad inputs before touching anything", async () => {
      for (
        const [inputs, message] of [
          [{ MINT_CERTIFICATE: "cfr1abc" }, "not a certificate"],
          [{ MINT_USERNAME: "hubot" }, "made for CN=octocat, not CN=hubot"],
          [{ MINT_USERNAME: "-bad-" }, "not a GitHub username"],
          // The workflow's concurrency group takes the login as typed, so a
          // trimmed one would mint outside its account's group.
          [{ MINT_USERNAME: " octocat" }, "not a GitHub username"],
          [{ MINT_REVOKE: "some" }, "not all, none or a key id to revoke"],
          [{ MINT_REVOKE: "" }, "MINT_REVOKE is not set"],
          [{ MINT_USERNAME: "" }, "MINT_USERNAME is not set"],
          [{ MINT_CERTIFICATE: "" }, "MINT_CERTIFICATE is not set"],
          [{ TEST_RECORDS_GCP_TOKEN: "" }, "TEST_RECORDS_GCP_TOKEN is not set"],
        ] as const
      ) {
        const log: string[] = [];
        await expect(mint(log, { MINT_REVOKE: "all", ...inputs })).rejects
          .toThrow(
            message,
          );
        expect(log).toEqual([]);
      }
    });
  });

  describe("error paths", () => {
    it("throws when reading the account fails outright", async () => {
      await expect(ensureServiceAccount(
        {
          token: "t",
          awaitVisibility: noWait,
          fetchImpl: sequenceFetch([{ status: 500 }], []),
        },
        "octocat",
      )).rejects.toThrow("reading");
    });

    it("throws when creating the account fails", async () => {
      await expect(ensureServiceAccount(
        {
          token: "t",
          awaitVisibility: noWait,
          fetchImpl: sequenceFetch([{ status: 404 }, { status: 403 }], []),
        },
        "octocat",
      )).rejects.toThrow("creating");
    });

    it("throws with the text of a refusal that is not JSON", async () => {
      await expect(ensureServiceAccount(
        {
          token: "t",
          awaitVisibility: noWait,
          fetchImpl: (input: URL | RequestInfo) =>
            Promise.resolve(
              String(input).endsWith("/serviceAccounts")
                ? new Response("Permission denied", { status: 403 })
                : new Response("", { status: 404 }),
            ),
        },
        "octocat",
      )).rejects.toThrow(/^creating \S+ failed: HTTP 403 .*Permission denied/);
    });

    it("throws when re-enabling the account fails", async () => {
      await expect(ensureServiceAccount(
        {
          token: "t",
          awaitVisibility: noWait,
          fetchImpl: sequenceFetch([
            { status: 200, json: { ...OCTOCATS, disabled: true } },
            { status: 500 },
          ], []),
        },
        "octocat",
      )).rejects.toThrow("enabling");
    });

    it("throws when the folder cannot be created", async () => {
      await expect(ensurePersonFolder(
        {
          token: "t",
          awaitVisibility: noWait,
          fetchImpl: sequenceFetch([{ status: 403 }], []),
        },
        "b",
        "p",
        "octocat",
        "sa@x",
      )).rejects.toThrow("creating folder");
    });

    it("throws when the folder policy cannot be read or written", async () => {
      await expect(ensurePersonFolder(
        {
          token: "t",
          awaitVisibility: noWait,
          fetchImpl: sequenceFetch([{ status: 200 }, { status: 500 }], []),
        },
        "b",
        "p",
        "octocat",
        "sa@x",
      )).rejects.toThrow("reading IAM");
      await expect(ensurePersonFolder(
        {
          token: "t",
          awaitVisibility: noWait,
          fetchImpl: sequenceFetch([
            { status: 200 },
            { status: 200, json: { bindings: [], etag: "e" } },
            { status: 409 },
          ], []),
        },
        "b",
        "p",
        "octocat",
        "sa@x",
      )).rejects.toThrow("granting");
    });
  });
});
