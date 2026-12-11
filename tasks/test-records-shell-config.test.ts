import { expect } from "@std/expect";
import { join } from "@std/path";
import type { Environment } from "@commonfabric/test-support/records";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import {
  exportLine,
  MARKER,
  profileCandidates,
  profilesToInspect,
  reexportFromProfiles,
  settingLine,
  shellKind,
  stripMarkedBlock,
  unexportFromProfiles,
} from "./test-records-shell-config.ts";

const VARIABLE = "CF_TEST_RECORDS_KEY_FILE";

function environment(values: Record<string, string>): Environment {
  return (name) => values[name];
}

describe("test-records-shell-config", () => {
  let home: string;
  let KEY_PATH: string;

  beforeEach(async () => {
    home = await Deno.makeTempDir({ prefix: "test-records-profile-" });
    KEY_PATH = join(home, "k.json");
  });

  afterEach(async () => {
    await Deno.remove(home, { recursive: true }).catch(() => {});
  });

  /** A zsh profile holding the export as the key tool wrote it. */
  async function writeMarkedExport(text = ""): Promise<void> {
    await Deno.writeTextFile(
      join(home, ".zshenv"),
      `${text}${MARKER}\n${exportLine("zsh", VARIABLE, KEY_PATH, home)}\n`,
    );
  }

  describe("shellKind()", () => {
    it("returns the family named by SHELL", () => {
      expect(shellKind(environment({ SHELL: "/bin/zsh" }))).toBe("zsh");
      expect(shellKind(environment({ SHELL: "/usr/bin/bash" }))).toBe("bash");
      expect(shellKind(environment({ SHELL: "/opt/homebrew/bin/fish" })))
        .toBe("fish");
    });

    it("returns posix for an unset or unfamiliar shell", () => {
      expect(shellKind(environment({}))).toBe("posix");
      expect(shellKind(environment({ SHELL: "/bin/ksh" }))).toBe("posix");
    });
  });

  describe("profileCandidates()", () => {
    it("returns the zsh profile every shell reads, under ZDOTDIR", () => {
      expect(
        profileCandidates(
          environment({ SHELL: "/bin/zsh", HOME: "/h", ZDOTDIR: "/z" }),
          "linux",
        ),
      ).toEqual(["/z/.zshenv"]);
    });

    it("returns the home zsh profile without ZDOTDIR", () => {
      expect(
        profileCandidates(environment({ SHELL: "/bin/zsh", HOME: "/h" })),
      ).toEqual(["/h/.zshenv"]);
    });

    it("orders the bash profiles by the ones the platform reads first", () => {
      const env = environment({ SHELL: "/bin/bash", HOME: "/h" });
      expect(profileCandidates(env, "darwin")).toEqual([
        "/h/.bash_profile",
        "/h/.bashrc",
      ]);
      expect(profileCandidates(env, "linux")).toEqual([
        "/h/.bashrc",
        "/h/.bash_profile",
      ]);
    });

    it("returns the fish configuration under the configuration home", () => {
      expect(
        profileCandidates(
          environment({
            SHELL: "/bin/fish",
            HOME: "/h",
            XDG_CONFIG_HOME: "/c",
          }),
        ),
      ).toEqual(["/c/fish/config.fish"]);
      expect(
        profileCandidates(environment({ SHELL: "/bin/fish", HOME: "/h" })),
      ).toEqual(["/h/.config/fish/config.fish"]);
    });

    it("returns the shared profile for anything else", () => {
      expect(profileCandidates(environment({ HOME: "/h" }))).toEqual([
        "/h/.profile",
      ]);
    });

    it("returns nothing without a home directory", () => {
      expect(profileCandidates(environment({ SHELL: "/bin/zsh" }))).toEqual([]);
    });
  });

  describe("profilesToInspect()", () => {
    it("returns every zsh profile read after the one written", () => {
      expect(profilesToInspect(environment({ SHELL: "/bin/zsh", HOME: "/h" })))
        .toEqual(["/h/.zprofile", "/h/.zshrc", "/h/.zlogin"]);
    });

    it("returns nothing for a shell with one profile", () => {
      expect(profilesToInspect(environment({ SHELL: "/bin/bash", HOME: "/h" })))
        .toEqual([]);
      expect(profilesToInspect(environment({ HOME: "/h" }))).toEqual([]);
    });
  });

  describe("exportLine()", () => {
    it("returns an export for posix shells", () => {
      expect(exportLine("zsh", VARIABLE, "/k.json")).toBe(
        `export ${VARIABLE}="/k.json"`,
      );
    });

    it("returns a global set for fish", () => {
      expect(exportLine("fish", VARIABLE, "/k.json")).toBe(
        `set -gx ${VARIABLE} "/k.json"`,
      );
    });

    it("writes a path under the home directory through $HOME", () => {
      expect(exportLine("zsh", VARIABLE, "/h/.config/k.json", "/h")).toBe(
        `export ${VARIABLE}="$HOME/.config/k.json"`,
      );
    });

    it("escapes what a shell would otherwise act on", () => {
      expect(exportLine("zsh", VARIABLE, '/h/$(id)/`id`/"q"/b\\s/k.json', "/h"))
        .toBe(
          `export ${VARIABLE}=` +
            '"$HOME/\\$(id)/\\`id\\`/\\"q\\"/b\\\\s/k.json"',
        );
    });

    it("escapes for fish, which has no backtick", () => {
      expect(exportLine("fish", VARIABLE, "/h/$(id)/`id`/k.json", "/h")).toBe(
        `set -gx ${VARIABLE} "$HOME/\\$(id)/\`id\`/k.json"`,
      );
    });
  });

  describe("settingLine()", () => {
    it("returns the line an export, an assignment, or fish's set is", () => {
      for (
        const line of [
          `export ${VARIABLE}="/k.json"`,
          `${VARIABLE}=/k.json`,
          `set -gx ${VARIABLE} "/k.json"`,
          `set ${VARIABLE} "/k.json"`,
        ]
      ) {
        expect(settingLine(`alias l=ls\n  ${line}\n`, VARIABLE)).toBe(line);
      }
    });

    it("returns undefined for a mention that sets nothing", () => {
      expect(settingLine(`# ${VARIABLE}=/k.json is the opt-in\n`, VARIABLE))
        .toBeUndefined();
      expect(settingLine(`echo "$${VARIABLE}"\n`, VARIABLE)).toBeUndefined();
      expect(settingLine(`export ${VARIABLE}_OTHER=/k.json\n`, VARIABLE))
        .toBeUndefined();
      expect(settingLine("", VARIABLE)).toBeUndefined();
    });
  });

  describe("stripMarkedBlock()", () => {
    const WRITTEN = `export ${VARIABLE}="/k.json"`;

    it("takes out the marker, its line, and the blank line before it", () => {
      const text = `alias l=ls\n\n${MARKER}\n${WRITTEN}\n`;
      expect(stripMarkedBlock(text, WRITTEN)).toEqual({
        text: "alias l=ls\n",
        removed: true,
      });
    });

    it("leaves a marker that introduces something else", () => {
      const text = `${MARKER}\necho hello\n`;
      expect(stripMarkedBlock(text, WRITTEN)).toEqual({
        text,
        removed: false,
      });
    });

    it("leaves a marked line a person has since edited", () => {
      const text = `${MARKER}\nexport ${VARIABLE}="/somewhere/else.json"\n`;
      expect(stripMarkedBlock(text, WRITTEN)).toEqual({
        text,
        removed: false,
      });
    });

    it("leaves a line the tool did not write", () => {
      const text = `${WRITTEN}\n`;
      expect(stripMarkedBlock(text, WRITTEN)).toEqual({
        text,
        removed: false,
      });
    });
  });

  describe("unexportFromProfiles()", () => {
    function zshEnv(): Environment {
      return environment({ SHELL: "/bin/zsh", HOME: home });
    }

    it("removes what it wrote and leaves the rest of the file", async () => {
      await Deno.writeTextFile(join(home, ".zshrc"), "alias l=ls\n");
      await writeMarkedExport();

      const removals = await unexportFromProfiles(
        VARIABLE,
        [KEY_PATH],
        zshEnv(),
        "darwin",
      );

      expect(removals).toEqual([
        { path: join(home, ".zshenv"), outcome: "removed" },
      ]);
      expect(await Deno.readTextFile(join(home, ".zshenv"))).toBe("");
      expect(await Deno.readTextFile(join(home, ".zshrc"))).toBe(
        "alias l=ls\n",
      );
    });

    it("keeps a line the tool did not write", async () => {
      await Deno.writeTextFile(
        join(home, ".zshenv"),
        `export ${VARIABLE}="/elsewhere.json"\n`,
      );

      const removals = await unexportFromProfiles(
        VARIABLE,
        [KEY_PATH],
        zshEnv(),
        "darwin",
      );

      expect(removals).toEqual([{
        path: join(home, ".zshenv"),
        outcome: "kept",
        existing: `export ${VARIABLE}="/elsewhere.json"`,
      }]);
      expect(await Deno.readTextFile(join(home, ".zshenv"))).toBe(
        `export ${VARIABLE}="/elsewhere.json"\n`,
      );
    });

    describe("with a profile it cannot change", () => {
      const TEXT = `${MARKER}\nexport ${VARIABLE}="$HOME/k.json"\n`;

      /** Asks both to change the profile, and says what each did. */
      async function attempt(): Promise<unknown[]> {
        return [
          await unexportFromProfiles(VARIABLE, [KEY_PATH], zshEnv(), "darwin"),
          await reexportFromProfiles(
            VARIABLE,
            KEY_PATH,
            join(home, "moved.json"),
            zshEnv(),
            "darwin",
          ),
        ];
      }

      it("reports one it cannot read and leaves it", async () => {
        // A directory where the profile goes cannot be read as one.
        const profile = join(home, ".zshenv");
        await Deno.mkdir(join(profile, "inside"), { recursive: true });

        expect(await attempt()).toEqual([
          [{ path: profile, outcome: "inaccessible" }],
          { repointed: [], stuck: [] },
        ]);
      });

      it("reports one it can read but not rewrite and leaves it", async () => {
        // A profile linked into a directory that cannot be written, as a
        // read-only dotfiles checkout is.
        const store = join(home, "store");
        await Deno.mkdir(store);
        await Deno.writeTextFile(join(store, "zshenv"), TEXT);
        await Deno.symlink(join(store, "zshenv"), join(home, ".zshenv"));
        await Deno.chmod(store, 0o500);
        try {
          expect(await attempt()).toEqual([
            [{ path: join(home, ".zshenv"), outcome: "inaccessible" }],
            { repointed: [], stuck: [join(home, ".zshenv")] },
          ]);
        } finally {
          await Deno.chmod(store, 0o700);
        }
        expect(await Deno.readTextFile(join(store, "zshenv"))).toBe(TEXT);
      });
    });

    it("removes the line it wrote for each value it is given", async () => {
      const legacy = join(home, "old", "k.json");
      await Deno.writeTextFile(
        join(home, ".zshenv"),
        `alias l=ls\n\n${MARKER}\n${
          exportLine("zsh", VARIABLE, legacy, home)
        }\n`,
      );

      expect(
        await unexportFromProfiles(
          VARIABLE,
          [KEY_PATH, legacy],
          zshEnv(),
          "darwin",
        ),
      ).toEqual([{ path: join(home, ".zshenv"), outcome: "removed" }]);
      expect(await Deno.readTextFile(join(home, ".zshenv"))).toBe(
        "alias l=ls\n",
      );
    });

    it("returns nothing when no profile mentions it", async () => {
      await Deno.writeTextFile(join(home, ".zshenv"), "alias l=ls\n");
      expect(
        await unexportFromProfiles(VARIABLE, [KEY_PATH], zshEnv(), "darwin"),
      )
        .toEqual([]);
    });

    it("removes from a profile it only reads as well", async () => {
      await Deno.writeTextFile(
        join(home, ".zshrc"),
        `${MARKER}\nexport ${VARIABLE}="$HOME/k.json"\n`,
      );

      const removals = await unexportFromProfiles(
        VARIABLE,
        [KEY_PATH],
        zshEnv(),
        "darwin",
      );

      expect(removals).toEqual([
        { path: join(home, ".zshrc"), outcome: "removed" },
      ]);
    });
  });

  describe("reexportFromProfiles()", () => {
    function zshEnv(): Environment {
      return environment({ SHELL: "/bin/zsh", HOME: home });
    }

    it("points what it wrote at the new value, in place", async () => {
      await writeMarkedExport();
      await Deno.writeTextFile(join(home, ".zshenv"), "# end\n", {
        append: true,
      });
      const moved = join(home, "moved.json");

      expect(
        await reexportFromProfiles(
          VARIABLE,
          KEY_PATH,
          moved,
          zshEnv(),
          "darwin",
        ),
      ).toEqual({ repointed: [join(home, ".zshenv")], stuck: [] });
      expect(await Deno.readTextFile(join(home, ".zshenv"))).toBe(
        `${MARKER}\n${exportLine("zsh", VARIABLE, moved, home)}\n# end\n`,
      );
      // Done once, there is nothing left to do.
      expect(
        await reexportFromProfiles(
          VARIABLE,
          KEY_PATH,
          moved,
          zshEnv(),
          "darwin",
        ),
      ).toEqual({ repointed: [], stuck: [] });
    });

    it("leaves a line it did not write, whatever it names", async () => {
      const line = exportLine("zsh", VARIABLE, KEY_PATH, home);
      const other = `${MARKER}\n${
        exportLine("zsh", VARIABLE, join(home, "other.json"), home)
      }\n`;
      await Deno.writeTextFile(join(home, ".zshenv"), `${line}\n${other}`);

      expect(
        await reexportFromProfiles(
          VARIABLE,
          KEY_PATH,
          join(home, "moved.json"),
          zshEnv(),
          "darwin",
        ),
      ).toEqual({ repointed: [], stuck: [] });
      expect(await Deno.readTextFile(join(home, ".zshenv"))).toBe(
        `${line}\n${other}`,
      );
    });
  });
});
