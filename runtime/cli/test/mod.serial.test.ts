import { expect } from "@std/expect";
import { ValidationError } from "@cliffy/command";
import { holdRuntime } from "../lib/held-runtimes.ts";
import { main } from "../mod.ts";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

describe("main()", () => {
  // `main` reports a thrown failure through `console.error`, which each case
  // reads, and otherwise ends the process with the code a command left in
  // `Deno.exitCode`, which is where a command reports a failure it does not
  // throw.

  let error: typeof console.error;
  let printed: string[];

  beforeEach(() => {
    error = console.error;
    printed = [];
    console.error = (...args: unknown[]) => {
      printed.push(args.map(String).join(" "));
    };
  });

  afterEach(() => {
    console.error = error;
  });

  it("prints a command's failure on stderr, then exits 1", async () => {
    const exits: number[] = [];

    await main(["piece", "inspect"], {
      parse: () => Promise.reject(new Error("boom")),
      exitCode: () => 0,
      exit: (code) => {
        exits.push(code);
      },
    });

    expect(printed).toHaveLength(1);
    expect(printed[0]).toContain("boom");
    expect(exits).toEqual([1]);
  });

  it("exits with a usage error's own status", async () => {
    const exits: number[] = [];

    await main(["piece", "inspect"], {
      parse: () =>
        Promise.reject(new ValidationError("bad usage", { exitCode: 3 })),
      exit: (code) => {
        exits.push(code);
      },
    });

    expect(printed.join("\n")).toContain("bad usage");
    expect(exits).toEqual([3]);
  });

  it("ends with the code a command left in `Deno.exitCode`", async () => {
    const exits: number[] = [];

    await main([], {
      parse: () => {
        exits.push(-1);
        return Promise.resolve();
      },
      exitCode: () => 1,
      exit: (code) => {
        exits.push(code);
      },
    });

    expect(exits).toEqual([-1, 1]);
    expect(printed).toEqual([]);
  });

  it("prints `piece setsrc --json`'s `invalid-arguments` object on stdout for a command line the parser refuses, then exits 2", async () => {
    // The parser refuses `--revision-id` without its value before the
    // command's handler runs, so the object has to come from the parse.
    const log = console.log;
    const stdout: string[] = [];
    console.log = (...args: unknown[]) => {
      stdout.push(args.map(String).join(" "));
    };
    const exits: number[] = [];
    try {
      await main(["piece", "setsrc", "--json", "--revision-id"], {
        exit: (code) => {
          exits.push(code);
        },
      });
    } finally {
      console.log = log;
    }

    expect(exits).toEqual([2]);
    expect(stdout).toHaveLength(1);
    const printed = JSON.parse(stdout[0]);
    expect(printed.code).toBe("invalid-arguments");
    expect(printed.message).toContain("--revision-id");
    expect(printed.message).toBe(printed.message.trim());
  });

  it("prints `piece setsrc --json`'s `invalid-arguments` object once for arguments its handler refuses", async () => {
    // The handler refuses the value, prints the object and throws the usage
    // error on, and the parser's error handler meets that same error
    // afterwards. The command line itself parses. The handler writes to
    // stdout directly and the parser's handler through `console.log`, so
    // both are read, as one stream.

    const log = console.log;
    const writeSync = Deno.stdout.writeSync;
    const stdout: string[] = [];
    console.log = (...args: unknown[]) => {
      stdout.push(args.map(String).join(" "));
    };
    Deno.stdout.writeSync = (bytes: Uint8Array) => {
      stdout.push(new TextDecoder().decode(bytes).trimEnd());
      return bytes.length;
    };
    const exits: number[] = [];
    try {
      await main([
        "piece",
        "setsrc",
        "--json",
        "--version-origin",
        "wrong",
        "main.tsx",
      ], {
        exit: (code) => {
          exits.push(code);
        },
      });
    } finally {
      console.log = log;
      Deno.stdout.writeSync = writeSync;
    }

    expect(exits).toEqual([1]);
    expect(stdout).toHaveLength(1);
    const printed = JSON.parse(stdout[0]);
    expect(printed.code).toBe("invalid-arguments");
    expect(printed.message).toContain("--version-origin takes `agent`");
  });

  it("ends 0 when the command left the default", async () => {
    const exits: number[] = [];

    await main([], {
      parse: () => Promise.resolve(),
      exitCode: () => 0,
      exit: (code) => {
        exits.push(code);
      },
    });

    expect(exits).toEqual([0]);
  });

  describe("the runtimes a command held", () => {
    // A runtime still open as the process exits closes its memory
    // connections with their sessions never ended, which the server holds as
    // client demand for their detach grace; disposed first, it ends them.

    /**
     * Holds a runtime that records its disposals in `steps`, and returns it.
     * Its disposal aborts its teardown signal as it begins, as a `Runtime`'s
     * does.
     */
    const holdRecorded = (steps: string[], name: string, fails = false) => {
      const teardown = new AbortController();
      const runtime = {
        writeTeardownSignal: teardown.signal,
        dispose: () => {
          steps.push(`dispose ${name}`);
          teardown.abort();
          return fails
            ? Promise.reject(new Error(`${name} would not close`))
            : Promise.resolve();
        },
      };
      holdRuntime(runtime);
      return runtime;
    };

    it("disposes each before the process exits", async () => {
      const steps: string[] = [];

      await main([], {
        parse: () => {
          holdRecorded(steps, "first");
          holdRecorded(steps, "second");
          return Promise.resolve();
        },
        exitCode: () => 0,
        exit: (code) => {
          steps.push(`exit ${code}`);
        },
      });

      expect(steps).toEqual(["dispose first", "dispose second", "exit 0"]);
    });

    it("disposes each before the process exits after a command's failure", async () => {
      const steps: string[] = [];

      await main([], {
        parse: () => {
          holdRecorded(steps, "held");
          return Promise.reject(new Error("boom"));
        },
        exit: (code) => {
          steps.push(`exit ${code}`);
        },
      });

      expect(steps).toEqual(["dispose held", "exit 1"]);
    });

    it("reports a disposal that fails and exits with the command's code", async () => {
      const steps: string[] = [];
      const warn = console.warn;
      const warned: string[] = [];
      console.warn = (...args: unknown[]) => {
        warned.push(args.map(String).join(" "));
      };
      try {
        await main([], {
          parse: () => {
            holdRecorded(steps, "stuck", true);
            return Promise.resolve();
          },
          exitCode: () => 0,
          exit: (code) => {
            steps.push(`exit ${code}`);
          },
        });
      } finally {
        console.warn = warn;
      }

      expect(steps).toEqual(["dispose stuck", "exit 0"]);
      expect(warned.join("\n")).toContain("stuck would not close");
    });

    it("disposes no runtime its command disposed already, and disposes the rest", async () => {
      // A bulk run disposes each group's runtime as the group ends; one held
      // past that would stay alive for the rest of the run.

      const steps: string[] = [];

      await main([], {
        parse: async () => {
          const group = holdRecorded(steps, "group");
          holdRecorded(steps, "open");
          await group.dispose();
        },
        exitCode: () => 0,
        exit: (code) => {
          steps.push(`exit ${code}`);
        },
      });

      expect(steps).toEqual(["dispose group", "dispose open", "exit 0"]);
    });

    it("disposes nothing a previous run disposed", async () => {
      const steps: string[] = [];
      const run = () =>
        main([], {
          parse: () => Promise.resolve(),
          exitCode: () => 0,
          exit: (code) => {
            steps.push(`exit ${code}`);
          },
        });
      holdRecorded(steps, "once");

      await run();
      await run();

      expect(steps).toEqual(["dispose once", "exit 0", "exit 0"]);
    });
  });

  it("reads the real `Deno.exitCode` by default", async () => {
    const exits: number[] = [];
    const original = Deno.exitCode;
    try {
      await main([], {
        parse: () => {
          Deno.exitCode = 1;
          return Promise.resolve();
        },
        exit: (code) => {
          exits.push(code);
        },
      });
    } finally {
      Deno.exitCode = original;
    }

    expect(exits).toEqual([1]);
  });
});
