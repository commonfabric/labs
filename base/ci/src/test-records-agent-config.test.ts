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
  type AgentHarness,
  installedHarnesses,
  reexportFromAgentConfigs,
  unexportFromAgentConfigs,
  writeConfig,
} from "./test-records-agent-config.ts";

/** A writer that declines, as it does when the file moved under it. */
const declines = () => Promise.resolve(false);

const VARIABLE = "CF_TEST_RECORDS_KEY_FILE";
const KEY = "/h/.config/commonfabric/test-records-key.json";

describe("test-records-agent-config", () => {
  let home: string;
  let harnesses: readonly AgentHarness[];
  let env: Environment;
  let config: string;

  beforeEach(async () => {
    home = await Deno.makeTempDir({ prefix: "test-records-agent-" });
    harnesses = [{
      name: "Test Harness",
      home: (root) => join(root, ".harness"),
      config: (root) => join(root, ".harness", "settings.json"),
    }];
    env = (name) => name === "HOME" ? home : undefined;
    config = join(home, ".harness", "settings.json");
  });

  afterEach(async () => {
    await Deno.remove(home, { recursive: true }).catch(() => {});
  });

  /** A harness whose directory is there, as an installed one's is. */
  async function install(): Promise<void> {
    await Deno.mkdir(join(home, ".harness"), { recursive: true });
  }

  describe("installedHarnesses()", () => {
    it("returns the harnesses whose directory is there", async () => {
      await install();
      expect(await installedHarnesses(env, harnesses)).toEqual([
        { harness: harnesses[0]!, config },
      ]);
    });

    it("returns nothing for a harness that is not installed", async () => {
      expect(await installedHarnesses(env, harnesses)).toEqual([]);
      expect(await installedHarnesses(() => undefined, harnesses)).toEqual([]);
    });
  });

  describe("writeConfig()", () => {
    it("creates a configuration, leaving no temporary file beside it", async () => {
      await install();

      expect(await writeConfig(config, { theme: "auto" }, undefined)).toBe(
        true,
      );

      expect(JSON.parse(await Deno.readTextFile(config))).toEqual({
        theme: "auto",
      });
      const names: string[] = [];
      for await (const entry of Deno.readDir(join(home, ".harness"))) {
        names.push(entry.name);
      }
      expect(names).toEqual(["settings.json"]);
    });

    it("keeps the permissions the configuration already had", async () => {
      await install();
      const text = JSON.stringify({ theme: "auto" });
      await Deno.writeTextFile(config, text);
      await Deno.chmod(config, 0o600);

      expect(await writeConfig(config, { theme: "dark" }, text)).toBe(true);

      expect((await Deno.stat(config)).mode! & 0o777).toBe(0o600);
    });

    it("stands down when the configuration changed under it", async () => {
      await install();
      await Deno.writeTextFile(config, JSON.stringify({ theme: "dark" }));

      // The text the configuration was read from no longer describes the
      // file, which is what a harness writing its own settings looks
      // like from here.
      const wrote = await writeConfig(config, { theme: "auto" }, "{}");

      expect(wrote).toBe(false);
      expect(JSON.parse(await Deno.readTextFile(config))).toEqual({
        theme: "dark",
      });
    });
  });

  describe("unexportFromAgentConfigs()", () => {
    it("takes the variable out and the empty env block with it", async () => {
      await install();
      await Deno.writeTextFile(
        config,
        JSON.stringify({ theme: "auto", env: { [VARIABLE]: KEY } }),
      );

      const removals = await unexportFromAgentConfigs(
        VARIABLE,
        KEY,
        env,
        harnesses,
      );

      expect(removals).toEqual([
        { harness: "Test Harness", path: config, outcome: "removed" },
      ]);
      expect(JSON.parse(await Deno.readTextFile(config))).toEqual({
        theme: "auto",
      });
    });

    it("keeps the rest of the env block", async () => {
      await install();
      await Deno.writeTextFile(
        config,
        JSON.stringify({ env: { DEBUG: "true", [VARIABLE]: KEY } }),
      );

      await unexportFromAgentConfigs(VARIABLE, KEY, env, harnesses);

      expect(JSON.parse(await Deno.readTextFile(config))).toEqual({
        env: { DEBUG: "true" },
      });
    });

    it("keeps a value this tool did not write", async () => {
      await install();
      await Deno.writeTextFile(
        config,
        JSON.stringify({ env: { [VARIABLE]: "/elsewhere.json" } }),
      );

      const removals = await unexportFromAgentConfigs(
        VARIABLE,
        KEY,
        env,
        harnesses,
      );

      expect(removals).toEqual([{
        harness: "Test Harness",
        path: config,
        outcome: "kept",
        existing: "/elsewhere.json",
      }]);
      expect(JSON.parse(await Deno.readTextFile(config))).toEqual({
        env: { [VARIABLE]: "/elsewhere.json" },
      });
    });

    it("reports a removal that stood down as changed", async () => {
      await install();
      await Deno.writeTextFile(
        config,
        JSON.stringify({ env: { [VARIABLE]: KEY } }),
      );

      const removals = await unexportFromAgentConfigs(
        VARIABLE,
        KEY,
        env,
        harnesses,
        declines,
      );

      expect(removals[0]?.outcome).toBe("changed");
    });

    it("returns nothing for a configuration that never carried it", async () => {
      await install();
      await Deno.writeTextFile(config, JSON.stringify({ theme: "auto" }));

      expect(await unexportFromAgentConfigs(VARIABLE, KEY, env, harnesses))
        .toEqual([]);
    });

    it("reports a configuration that does not parse", async () => {
      await install();
      await Deno.writeTextFile(config, "{ not json");

      const removals = await unexportFromAgentConfigs(
        VARIABLE,
        KEY,
        env,
        harnesses,
      );

      expect(removals[0]?.outcome).toBe("unreadable");
      expect(await Deno.readTextFile(config)).toBe("{ not json");
    });

    it("returns nothing when there is no configuration at all", async () => {
      await install();
      expect(await unexportFromAgentConfigs(VARIABLE, KEY, env, harnesses))
        .toEqual([]);
    });
  });

  describe("reexportFromAgentConfigs()", () => {
    const MOVED = "/h/.config/commonfabric/moved.json";

    it("points a configuration carrying the old value at the new", async () => {
      await install();
      await Deno.writeTextFile(
        config,
        JSON.stringify({ theme: "auto", env: { [VARIABLE]: KEY, A: "b" } }),
      );

      expect(
        await reexportFromAgentConfigs(VARIABLE, KEY, MOVED, env, harnesses),
      ).toEqual([
        { harness: "Test Harness", path: config, outcome: "repointed" },
      ]);
      expect(JSON.parse(await Deno.readTextFile(config))).toEqual({
        theme: "auto",
        env: { [VARIABLE]: MOVED, A: "b" },
      });
    });

    it("leaves any other value alone and reports a file it cannot read", async () => {
      await install();
      const text = JSON.stringify({ env: { [VARIABLE]: "/elsewhere.json" } });
      await Deno.writeTextFile(config, text);
      expect(
        await reexportFromAgentConfigs(VARIABLE, KEY, MOVED, env, harnesses),
      ).toEqual([]);
      expect(await Deno.readTextFile(config)).toBe(text);

      await Deno.writeTextFile(config, "{ not json");
      expect(
        await reexportFromAgentConfigs(VARIABLE, KEY, MOVED, env, harnesses),
      ).toEqual([
        { harness: "Test Harness", path: config, outcome: "unreadable" },
      ]);
      expect(await Deno.readTextFile(config)).toBe("{ not json");

      await Deno.writeTextFile(config, JSON.stringify({ env: [] }));
      expect(
        await reexportFromAgentConfigs(VARIABLE, KEY, MOVED, env, harnesses),
      ).toEqual([
        { harness: "Test Harness", path: config, outcome: "unreadable" },
      ]);
    });

    it("reports a configuration that cannot be read at all", async () => {
      await install();
      await Deno.mkdir(config);

      expect(
        await reexportFromAgentConfigs(VARIABLE, KEY, MOVED, env, harnesses),
      ).toEqual([
        { harness: "Test Harness", path: config, outcome: "unreadable" },
      ]);
    });

    it("writes no configuration for a harness that has none", async () => {
      await install();
      expect(
        await reexportFromAgentConfigs(VARIABLE, KEY, MOVED, env, harnesses),
      ).toEqual([]);
      await expect(Deno.stat(config)).rejects.toThrow(Deno.errors.NotFound);
    });

    it("reports an update that stood down as changed", async () => {
      await install();
      await Deno.writeTextFile(
        config,
        JSON.stringify({ env: { [VARIABLE]: KEY } }),
      );

      expect(
        await reexportFromAgentConfigs(
          VARIABLE,
          KEY,
          MOVED,
          env,
          harnesses,
          declines,
        ),
      ).toEqual([
        { harness: "Test Harness", path: config, outcome: "changed" },
      ]);
    });
  });
});
