import { expect } from "@std/expect";
import { join } from "@std/path";

import {
  accountEmailFor,
  configDir,
  isRevocation,
  keyFilePath,
  type KeyNames,
  legacyConfigDir,
  movedKeyPath,
  parsePersonalKeyFile,
} from "./personal-key.ts";
import { describe, it } from "@commonfabric/test-support/test";

const NAMES: KeyNames = {
  dir: "bakery",
  legacy: { dir: "old-bakery", deliveryFiles: ["oven-identity.json"] },
  file: "oven-key.json",
  accountPrefix: "bakery-gh-",
  accountProject: "bakery-keys",
};

const KEY = {
  client_email: "bakery-gh-octocat@proj.iam.gserviceaccount.com",
  private_key: "-----BEGIN PRIVATE KEY-----\nx\n-----END PRIVATE KEY-----\n",
  token_uri: "https://oauth2.googleapis.com/token",
};

/** An environment holding exactly `values`. */
function envOf(values: Record<string, string>) {
  return (name: string): string | undefined => values[name];
}

describe("personal-key", () => {
  describe("accountEmailFor()", () => {
    const DOMAIN = "@bakery-keys.iam.gserviceaccount.com";

    it("returns the lowercased username's address when its id fits", async () => {
      expect(await accountEmailFor(NAMES, "Octocat")).toBe(
        `bakery-gh-octocat${DOMAIN}`,
      );
    });

    it("gives long usernames distinct ids of at most thirty characters", async () => {
      const one = await accountEmailFor(NAMES, "a-very-long-github-username-1");
      const two = await accountEmailFor(NAMES, "a-very-long-github-username-2");
      const [id, domain] = one.split("@");
      expect(id).toMatch(/^bakery-gh-[a-z-]+-[0-9a-f]{6}$/);
      expect(id!.length).toBeLessThanOrEqual(30);
      expect(`@${domain}`).toBe(DOMAIN);
      expect(two).not.toBe(one);
      expect(await accountEmailFor(NAMES, "A-very-long-github-username-1"))
        .toBe(one);
    });
  });

  describe("configDir()", () => {
    it("returns the directory under XDG_CONFIG_HOME when that is set", () => {
      expect(configDir(NAMES, envOf({ XDG_CONFIG_HOME: "/x", HOME: "/h" })))
        .toBe(join("/x", "bakery"));
    });

    it("returns the directory under HOME's .config otherwise", () => {
      // An empty XDG_CONFIG_HOME is as good as an unset one.
      expect(configDir(NAMES, envOf({ HOME: "/h" })))
        .toBe(join("/h", ".config", "bakery"));
      expect(configDir(NAMES, envOf({ XDG_CONFIG_HOME: "", HOME: "/h" })))
        .toBe(join("/h", ".config", "bakery"));
    });

    it("returns the directory under USERPROFILE where HOME is unset", () => {
      expect(configDir(NAMES, envOf({ USERPROFILE: "/u" })))
        .toBe(join("/u", ".config", "bakery"));
      expect(configDir(NAMES, envOf({ HOME: "/h", USERPROFILE: "/u" })))
        .toBe(join("/h", ".config", "bakery"));
    });

    it("returns undefined where no home is set", () => {
      expect(configDir(NAMES, envOf({}))).toBeUndefined();
      expect(configDir(NAMES, envOf({ XDG_CONFIG_HOME: "", HOME: "" })))
        .toBeUndefined();
    });
  });

  describe("keyFilePath()", () => {
    it("returns the key file's name in the configuration directory", () => {
      expect(keyFilePath(NAMES, envOf({ HOME: "/h" })))
        .toBe(join("/h", ".config", "bakery", "oven-key.json"));
      expect(keyFilePath(NAMES, envOf({ XDG_CONFIG_HOME: "/x" })))
        .toBe(join("/x", "bakery", "oven-key.json"));
    });

    it("returns undefined where no home is set", () => {
      expect(keyFilePath(NAMES, envOf({ XDG_CONFIG_HOME: "" })))
        .toBeUndefined();
    });
  });

  describe("legacyConfigDir()", () => {
    it("returns the legacy directory under the configuration home", () => {
      expect(legacyConfigDir(NAMES, envOf({ HOME: "/h" })))
        .toBe(join("/h", ".config", "old-bakery"));
      expect(legacyConfigDir(NAMES, envOf({ XDG_CONFIG_HOME: "/x" })))
        .toBe(join("/x", "old-bakery"));
    });

    it("returns undefined where no home is set, or no legacy one named", () => {
      const { legacy: _, ...current } = NAMES;
      expect(legacyConfigDir(NAMES, envOf({}))).toBeUndefined();
      expect(legacyConfigDir(current, envOf({ HOME: "/h" }))).toBeUndefined();
    });
  });

  describe("movedKeyPath()", () => {
    it("returns the shared directory's key for the legacy one's", () => {
      expect(movedKeyPath(NAMES, join("/x", "old-bakery", "oven-key.json")))
        .toBe(join("/x", "bakery", "oven-key.json"));
    });

    it("returns undefined for any other path", () => {
      const { legacy: _, ...current } = NAMES;
      for (
        const path of [
          join("/x", "bakery", "oven-key.json"),
          join("/x", "old-bakery", "oven-identity.json"),
          join("/x", "elsewhere", "oven-key.json"),
        ]
      ) {
        expect(movedKeyPath(NAMES, path)).toBeUndefined();
      }
      expect(movedKeyPath(current, join("/x", "old-bakery", "oven-key.json")))
        .toBeUndefined();
    });
  });

  describe("parsePersonalKeyFile()", () => {
    it("returns the key with the username field it carries", () => {
      const parsed = parsePersonalKeyFile(
        NAMES,
        JSON.stringify({ ...KEY, cf_username: "long-name-with-hash" }),
      );
      expect(parsed).toEqual({ ...KEY, cf_username: "long-name-with-hash" });
    });

    it("returns the username parsed from the account email otherwise", () => {
      expect(parsePersonalKeyFile(NAMES, JSON.stringify(KEY))?.cf_username)
        .toBe("octocat");
      expect(
        parsePersonalKeyFile(
          NAMES,
          JSON.stringify({ ...KEY, cf_username: "" }),
        )?.cf_username,
      ).toBe("octocat");
    });

    it("returns the key's id when the file carries one", () => {
      const ID = "0123456789abcdef0123456789abcdef01234567";
      const idOf = (private_key_id: unknown) =>
        parsePersonalKeyFile(NAMES, JSON.stringify({ ...KEY, private_key_id }));
      expect(idOf(ID)?.private_key_id).toBe(ID);
      // An id that is not one could only make every mint refuse it.
      expect(idOf("ab")).not.toHaveProperty("private_key_id");
      expect(idOf(7)).not.toHaveProperty("private_key_id");
      expect(parsePersonalKeyFile(NAMES, JSON.stringify(KEY)))
        .not.toHaveProperty("private_key_id");
    });

    it("returns the certificate when the file carries one", () => {
      const fields = {
        client_email: "bakery-gh-octocat@x",
        private_key: "pem",
        token_uri: "https://oauth2.googleapis.com/token",
      };
      const parse = (extra: Record<string, unknown>) =>
        parsePersonalKeyFile(NAMES, JSON.stringify({ ...fields, ...extra }));
      expect(parse({ certificate: "MII=" })?.certificate).toBe("MII=");
      expect(parse({})?.certificate).toBeUndefined();
      expect(parse({ certificate: 1 })?.certificate).toBeUndefined();
    });

    it("returns undefined for a key with no derivable username", () => {
      // The prefix is the names' own, and a username has a character.
      for (
        const client_email of [
          "other@proj.example",
          "test-records-gh-octocat@proj.example",
          "bakery-gh-@proj.example",
          "bakery-gh-octocat",
        ]
      ) {
        expect(
          parsePersonalKeyFile(NAMES, JSON.stringify({ ...KEY, client_email })),
        ).toBeUndefined();
      }
    });

    it("returns undefined for malformed JSON", () => {
      expect(parsePersonalKeyFile(NAMES, "{nope")).toBeUndefined();
    });

    it("returns undefined for JSON that is not an object", () => {
      expect(parsePersonalKeyFile(NAMES, '"octocat"')).toBeUndefined();
      expect(parsePersonalKeyFile(NAMES, "null")).toBeUndefined();
    });

    it("returns undefined for a key missing its email or private key", () => {
      const { client_email: _, ...noEmail } = KEY;
      const { private_key: __, ...noPrivate } = KEY;
      expect(parsePersonalKeyFile(NAMES, JSON.stringify(noEmail)))
        .toBeUndefined();
      expect(parsePersonalKeyFile(NAMES, JSON.stringify(noPrivate)))
        .toBeUndefined();
    });

    it("returns undefined for any token endpoint but Google's", () => {
      expect(parsePersonalKeyFile(
        NAMES,
        JSON.stringify({
          ...KEY,
          token_uri: "http://oauth2.googleapis.com/token",
        }),
      )).toBeUndefined();
      expect(parsePersonalKeyFile(
        NAMES,
        JSON.stringify({
          ...KEY,
          token_uri: "https://oauth2.example/token",
        }),
      )).toBeUndefined();
    });
  });

  describe("isRevocation()", () => {
    it("returns true for all, none and a key id, and for nothing else", () => {
      for (const text of ["all", "none", "0123456789".repeat(4)]) {
        expect(isRevocation(text)).toBe(true);
      }
      for (const text of ["", "All", "0123", "../keys/x", undefined, 1]) {
        expect(isRevocation(text)).toBe(false);
      }
    });
  });
});
