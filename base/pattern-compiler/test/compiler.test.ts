import { assert, assertEquals } from "@std/assert";
import { describe, it } from "@commonfabric/test-support/test";
import { fromFileUrl } from "@std/path";
import {
  analyzePatternFlows,
  compilePattern,
  createPatternBatch,
} from "../src/compile.ts";
import { parseFieldLock } from "../src/field-lock.ts";

const fixture = new URL("./fixtures/public-message-count.ts", import.meta.url);

async function withSource(
  rewrite: (source: string) => string,
  check: (path: string) => void,
  source = fixture,
) {
  const path = await Deno.makeTempFile({
    suffix: source.pathname.endsWith(".tsx") ? ".tsx" : ".ts",
  });
  try {
    await Deno.writeTextFile(path, rewrite(await Deno.readTextFile(source)));
    check(path);
  } finally {
    await Deno.remove(path);
  }
}

describe("analyzePatternFlows", () => {
  const fixture = new URL("./fixtures/declared-flow.ts", import.meta.url);
  const reply = (value: unknown) =>
    new TextEncoder().encode(JSON.stringify(value));

  it("records an event array as an influence when membership controls a write", async () => {
    await withSource(
      (source) =>
        source.replaceAll("{ text: string }", "{ choices: string[] }")
          .replace(
            'publicRows.putKey("message", { message: event.text });',
            'if (event.choices.includes("north")) publicRows.putKey("message", { message: "Matched" });',
          ),
      (path) => {
        const result = analyzePatternFlows(path, (bytes) => {
          const request = JSON.parse(new TextDecoder().decode(bytes));
          const verdicts = request.pairs.map((
            pair: { source: { kind: string }[] },
          ) =>
            pair.source.some((term) => term.kind === "dynamic")
              ? "not_static"
              : "allowed"
          );
          return reply({ ok: true, verdicts });
        });
        assert(result.ok, JSON.stringify(result));
        const site = result.sites.find((site) =>
          site.event === "supplied" && site.target === "publicRows.message"
        );
        assert(site);
        assertEquals(site.declaredVerdict, "allowed");
        assertEquals(site.verdict, "not_static");
        assert(
          site.influences.some((read) =>
            read.kind === "control" && read.read === "input"
          ),
        );
      },
      fixture,
    );
  });

  it("remaps each batch to its referenced audiences and preserves verdict order when splitting", async () => {
    const fields = Array.from({ length: 135 }, (_, i) => `field${i}`);
    const declarations = fields.map((field) =>
      `${field}: MaxConfidentiality<string, readonly [CfcUserAtom & { readonly subject: "did:example:${field}" }]>;`
    );
    const source = `
      import { type CfcUserAtom, type MaxConfidentiality, handler, pattern, type PerSpace, type Verb } from "@commonfabric/pattern-language";
      import { type LocalRelation } from "@commonfabric/pattern-language/prototype";
      interface Row { ${declarations.join("\n")} }
      interface State { rows: PerSpace<LocalRelation<Row, "writer">>; }
      interface Outputs { save: Verb<{ unused: string }>; }
      const save = handler<{unused:string}, State>((_event, { rows }) => {
        rows.putKey("id", { ${
      fields.map((field) => `${field}: "value"`).join(",")
    } });
      });
      export default pattern<State, Outputs>(({rows}) => ({save: save({rows})}));
    `;
    await withSource(() => source, (path) => {
      let splits = 0;
      const result = analyzePatternFlows(path, (bytes) => {
        const { pairs, policies } = JSON.parse(new TextDecoder().decode(bytes));
        if (pairs.length > 32) {
          splits++;
          return reply({ ok: false, error: { code: "request_too_large" } });
        }
        const used = new Set<number>();
        const verdicts = pairs.map(
          (pair: { destination: { policy: number }[] }) => {
            const ids = pair.destination.map((term) => term.policy);
            ids.forEach((id) => used.add(id));
            const subject = policies[ids[1]].confidentiality[0][0].user;
            return Number(subject.slice("did:example:field".length)) % 2 === 0
              ? "allowed"
              : "refused";
          },
        );
        assertEquals(used.size, policies.length);
        return reply({ ok: true, verdicts });
      });
      assert(result.ok, JSON.stringify(result));
      assert(splits > 0);
      assertEquals(
        result.sites.map((
          site,
        ) => [site.target, site.declaredVerdict, site.verdict]),
        fields.toSorted().map((field) => {
          const verdict = Number(field.slice("field".length)) % 2 === 0
            ? "allowed"
            : "refused";
          return [`rows.${field}`, verdict, verdict];
        }),
      );
      assertEquals(result.diagnostics.length, 67);
      assert(
        result.diagnostics.every((diagnostic) =>
          diagnostic.severity === "error"
        ),
      );
    });
  });

  it("reports an indivisible over-budget site at the author's write", async () => {
    const source = await Deno.readTextFile(fixture);
    const result = analyzePatternFlows(
      fromFileUrl(fixture),
      () => reply({ ok: false, error: { code: "request_too_large" } }),
    );
    assert(!result.ok);
    const [diagnostic] = result.diagnostics;
    assertEquals(diagnostic.code, "FlowBudget");
    assert(
      source.split("\n")[diagnostic.line - 1].includes("publicRows.putKey"),
    );
  });
});

describe("compilePattern", () => {
  it("rechecks changed declarations and clears an earlier root's augmentation", async () => {
    const batch = createPatternBatch();
    const original = await Deno.readTextFile(fixture);
    const other = fromFileUrl(
      new URL("./fixtures/label-glyph.ts", import.meta.url),
    );
    await withSource(() => original, (path) => {
      for (
        const text of [
          original,
          original +
          "\ndeclare global { interface Array<T> { length: string } }",
          original + "\nconst observed = Date.now();",
          original,
        ]
      ) {
        Deno.writeTextFileSync(path, text);
        const isolated = compilePattern(path);
        assertEquals(isolated.ok, text === original);
        assertEquals(batch(path), isolated);
        assertEquals(batch(other), compilePattern(other));
      }
    });
  });

  it("refuses a durable handler that reads a tab-local choice", async () => {
    const board = new URL(
      "../../../row-patterns/samples/tab-board.tsx",
      import.meta.url,
    );
    await withSource(
      (source) =>
        source.replace('Pick<State, "records">', "State")
          .replace("(event, { records })", "(event, { records, chosen })")
          .replace("group: event.group, title", "group: chosen.get(), title")
          .replace("file({ records })", "file({ records, chosen })"),
      (path) => {
        const result = compilePattern(path);
        assert(!result.ok);
        assert(
          result.diagnostics.some(({ message }) =>
            message.includes("Keep handler file entirely in its declared scope")
          ),
        );
      },
      board,
    );
  });

  it("checks dense scalar local arrays before emitting a capture", async () => {
    const source = new URL("./fixtures/dispatch-choices.ts", import.meta.url);
    for (
      const literal of [
        "[previous,,null]",
        "[...[previous]]",
        `[${Array(129).fill("previous").join(",")}]`,
      ]
    ) {
      await withSource(
        (text) => text.replace("[previous, event.alternate, null]", literal),
        (file) => {
          const result = compilePattern(file);
          assert(!result.ok);
          assertEquals(
            result.diagnostics[0].message,
            "Capture at most 128 dense scalar array elements",
          );
        },
        source,
      );
    }
  });

  it("checks sibling scalar imports, preserves their exact text, and refuses path or type escapes", async () => {
    const author = new URL(
      "./fixtures/dispatch-with-policy.ts",
      import.meta.url,
    );
    const helper = new URL("./fixtures/dispatch-policy.ts", import.meta.url);
    const helperText = await Deno.readTextFile(helper);
    const sourceText = await Deno.readTextFile(author);
    const result = compilePattern(fromFileUrl(author), undefined, false, true);
    assert(result.ok, JSON.stringify(result));
    assertEquals(result.sourceModules, { "dispatch-policy.ts": helperText });
    assertEquals(
      result.debugSites?.map(({ event, module }) => [event, module]),
      [["dispatch", ""]],
    );

    const directory = await Deno.makeTempDir();
    const sourcePath = `${directory}/pattern.ts`;
    const helperPath = `${directory}/dispatch-policy.ts`;
    try {
      const helperImport = sourceText.indexOf("import {\n  mayDispatch");
      assert(helperImport >= 0);
      const afterImport = sourceText.indexOf(";", helperImport) + 1;
      const inlineSource = sourceText.slice(0, helperImport) +
        helperText.replaceAll("export ", "").replace(
          "mayDispatch",
          "eligible",
        ) +
        sourceText.slice(afterImport);
      await Deno.writeTextFile(sourcePath, inlineSource);
      const inline = compilePattern(sourcePath);
      assert(inline.ok, JSON.stringify(inline));
      assertEquals(inline.plan, result.plan);

      await Deno.writeTextFile(sourcePath, sourceText);
      await Deno.symlink(fromFileUrl(helper), helperPath);
      let refused = compilePattern(sourcePath);
      assert(!refused.ok);
      assert(refused.diagnostics.some(({ code }) => code === "TS2307"));

      await Deno.remove(helperPath);
      await Deno.writeTextFile(
        helperPath,
        '/// <reference path="../outside.ts" />\n' + helperText,
      );
      refused = compilePattern(sourcePath);
      assert(!refused.ok);
      assertEquals(
        refused.diagnostics[0].message,
        "A sibling helper module cannot use reference directives",
      );

      await Deno.writeTextFile(
        helperPath,
        helperText.replace(
          "export const remainingAfterDispatch",
          "export let remainingAfterDispatch",
        ),
      );
      refused = compilePattern(sourcePath);
      assert(!refused.ok);
      assertEquals(refused.diagnostics[0].file, helperPath);

      const expanding = Array.from({ length: 11 }, (_, index) => {
        const body = index === 0
          ? "units >= 2"
          : `check${index - 1}(units) && check${index - 1}(units)`;
        return `function check${index}(units: number): boolean { return ${body}; }`;
      }).join("\n");
      await Deno.writeTextFile(
        helperPath,
        helperText.replace(
          "return hasCapacity(units, 2);",
          "return check10(units);",
        ) + expanding,
      );
      refused = compilePattern(sourcePath);
      assert(!refused.ok);
      assertEquals(
        refused.diagnostics[0].message,
        "Sibling helper expansion exceeds its call or depth bound",
      );

      await Deno.writeTextFile(helperPath, helperText);
      await Deno.writeTextFile(
        sourcePath,
        sourceText.replace(
          "eligible(enabled, units)",
          'eligible(enabled, "wrong")',
        ),
      );
      refused = compilePattern(sourcePath);
      assert(!refused.ok);
      assert(refused.diagnostics.some(({ code }) => code === "TS2345"));
    } finally {
      await Deno.remove(directory, { recursive: true });
    }
  });

  it("takes a sorted prefix after projecting stable row identity", async () => {
    const fixture = new URL(
      "../../../row-patterns/samples/thread-window.ts",
      import.meta.url,
    );
    const window = compilePattern(fromFileUrl(fixture));
    assert(window.ok, JSON.stringify(window));
    await withSource(
      (source) =>
        source.replace(/\n\s+\.slice\(0, 3\);/, ";")
          .replace(".map((row)", ".slice(0, 3).map((row)"),
      (path) => {
        const priorSyntax = compilePattern(path);
        assert(priorSyntax.ok, JSON.stringify(priorSyntax));
        assertEquals(window.plan, priorSyntax.plan);
      },
      fixture,
    );
    await withSource(
      (source) =>
        source.replace("sentAt: row.postedAt,", "sentAt: row.postedAt + 1,"),
      (path) => {
        const unsafe = compilePattern(path);
        assert(!unsafe.ok);
        assert(
          unsafe.diagnostics.some(({ message }) =>
            message === "Select a row field or literal before taking a prefix"
          ),
        );
      },
      fixture,
    );
  });

  it("emits both forms of a public item archive declaration", async () => {
    const detail = ["edition", "notes"];
    for (const withSummary of [false, true]) {
      const args = withSummary
        ? ["provenance", detail, "entries", ["edition"]]
        : ["provenance", detail];
      await withSource(
        (source) =>
          `import { publicItemArchive } from "@commonfabric/pattern-language/prototype";
          export const archive = publicItemArchive(${
            args.map((arg) => JSON.stringify(arg)).join(",")
          });
          ${source}`,
        (file) => {
          const result = compilePattern(file);
          assert(result.ok, JSON.stringify(result));
          assertEquals(result.publicItemArchive, {
            output: "provenance",
            fields: detail,
            ...(withSummary && {
              summary: { window: "entries", fields: ["edition"] },
            }),
          });
        },
      );
    }
  });

  it("diagnoses unsafe item archive names, lists, and summary fields in source", async () => {
    const size = "Declare one to sixteen archive fields";
    const field = "Choose distinct, nonreserved archive fields";
    const output = "Choose a nonreserved archive output name";
    const oversized = Array.from({ length: 17 }, (_, index) => `f${index}`);
    const detail = ["edition", "notes"];
    for (
      const [args, message] of [
        [["constructor", detail], output],
        [["provenance", []], size],
        [["provenance", oversized], size],
        [["provenance", ["actor"]], field],
        [["provenance", ["edition", "edition"]], field],
        [["activity", detail, "entries", ["edition"]], output],
        [["provenance", detail, "entries", []], size],
        [["provenance", detail, "entries", oversized], size],
        [["provenance", detail, "entries", ["role"]], field],
        [["provenance", detail, "entries", ["edition", "edition"]], field],
        [
          ["provenance", detail, "entries", ["title"]],
          "Choose archive summary fields from the detail projection",
        ],
      ] as const
    ) {
      await withSource(
        (source) =>
          `import { publicItemArchive } from "@commonfabric/pattern-language/prototype";
          export const archive = publicItemArchive(${
            args.map((arg) => JSON.stringify(arg)).join(",")
          });
          ${source}`,
        (file) => {
          const result = compilePattern(file);
          assert(!result.ok);
          assertEquals(result.diagnostics[0].code, "Unsupported");
          assertEquals(result.diagnostics[0].message, message);
        },
      );
    }
  });

  it("checks child defaults against render fields and the installed text limit", async () => {
    const fixture = new URL(
      "../../../row-patterns/samples/shared-occurrences.tsx",
      import.meta.url,
    );
    const defaults = 'done: false, seenTitle: ""';
    for (
      const [replacement, valid] of [
        ['done: false, seenTitle: "' + "é".repeat(2048) + '"', true],
        ['done: false, seenTitle: "' + "é".repeat(2049) + '"', false],
        ['done: "false", seenTitle: ""', false],
        ['done: false, seenTitle: "", extra: 0', false],
      ] as const
    ) {
      await withSource(
        (source) => source.replace(defaults, replacement),
        (path) => {
          const result = compilePattern(path);
          assertEquals(result.ok, valid);
          if (!result.ok) {
            const lines = Deno.readTextFileSync(path).split("\n");
            assert(
              result.diagnostics.some(({ line }) =>
                lines[line - 1].includes("defaults:")
              ),
            );
          }
        },
        fixture,
      );
    }
  });

  it("binds one imported child's handler under distinct parent verb names", () => {
    const fixture = (name: string) =>
      fromFileUrl(
        new URL(`../../../row-patterns/samples/${name}.tsx`, import.meta.url),
      );
    const owned = compilePattern(fixture("owned-items"));
    const queue = compilePattern(fixture("personal-queue"));
    assert(owned.ok, JSON.stringify(owned));
    assert(queue.ok, JSON.stringify(queue));
    assertEquals(owned.sourceModules, {
      "owned-item.child.tsx": Deno.readTextFileSync(
        fixture("owned-item.child"),
      ),
    });
    assertEquals(queue.sourceModules, owned.sourceModules);
    assertEquals(owned.plan.events.setDone, queue.plan.events.finishItem);
    assertEquals(owned.plan.view.items, queue.plan.view.items);
    assert(JSON.stringify(owned.template).includes('"verb":"setDone"'));
    assert(JSON.stringify(queue.template).includes('"verb":"finishItem"'));
    assert(!Object.hasOwn(queue.plan.events, "setDone"));
  });

  it("requires the imported child source to reside beside the parent", async () => {
    const samples = new URL("../../../row-patterns/samples/", import.meta.url);
    const directory = await Deno.makeTempDir();
    try {
      const parent = directory + "/parent";
      await Deno.mkdir(parent);
      const path = parent + "/owned-items.tsx";
      const child = "owned-item.child.tsx";
      await Deno.copyFile(new URL("owned-items.tsx", samples), path);
      await Deno.copyFile(new URL(child, samples), directory + "/" + child);
      await Deno.symlink("../" + child, parent + "/" + child);
      const result = compilePattern(path);
      assert(!result.ok);
      assert(result.diagnostics.some(({ message }) => message.includes(child)));
    } finally {
      await Deno.remove(directory, { recursive: true });
    }
  });

  it("refuses an imported child left out of the template", async () => {
    const samples = new URL("../../../row-patterns/samples/", import.meta.url);
    const directory = await Deno.makeTempDir();
    try {
      await Deno.copyFile(
        new URL("owned-item.child.tsx", samples),
        `${directory}/owned-item.child.tsx`,
      );
      const source = await Deno.readTextFile(
        new URL("owned-items.tsx", samples),
      );
      const path = `${directory}/parent.tsx`;
      await Deno.writeTextFile(
        path,
        source.replace(
          "<Item key={item.$key} item={item} />",
          "<span key={item.$key}>{item.title}</span>",
        ),
      );
      const result = compilePattern(path);
      assert(!result.ok);
      assert(
        result.diagnostics.some(({ message }) =>
          message.includes("unused child")
        ),
      );
    } finally {
      await Deno.remove(directory, { recursive: true });
    }
  });

  function withChatAdapter(source: string): string {
    const view = source.indexOf("  [UI]: template(");
    assert(view > 0);
    return 'import type { FabriChatPresentation } from "@commonfabric/pattern-language/prototype";\n' +
      source.slice(0, view) +
      '  [UI]: template("fabrichat", (view: FabriChatPresentation, verbs: Verbs) => <section />),\n}));\n';
  }

  it("refuses a host adapter's incompatible backing projection", async () => {
    await withSource(
      (source) =>
        withChatAdapter(source).replace(
          "issuer: row.issuer,",
          "issuer: row.text,",
        )
          .replace('issuer: Message["issuer"];', "issuer: string;"),
      (path) => {
        const result = compilePattern(path);
        assert(!result.ok);
        assert(
          result.diagnostics.some(({ message }) =>
            message.includes("projected messages rows with issuer")
          ),
        );
      },
      new URL("../../../row-patterns/playable/fabrichat.tsx", import.meta.url),
    );
  });

  it("refuses malformed optional rows used by a host adapter", async () => {
    await withSource(
      (source) =>
        withChatAdapter(source).replace(
          "mainReplies: { $key: string }[];",
          "mainReplies: string;",
        )
          .replace(
            "mainReplies: mainReplies.toSorted(compareRowKeys).map((row) => ({\n    $key: rowKey(row),\n  })),",
            'mainReplies: "not rows",',
          ),
      (path) => {
        const result = compilePattern(path);
        assert(!result.ok);
        assert(
          result.diagnostics.some(({ message }) =>
            message.includes("projected mainReplies rows with $key")
          ),
          JSON.stringify(result.diagnostics),
        );
      },
      new URL("../../../row-patterns/playable/fabrichat.tsx", import.meta.url),
    );
  });

  it("preserves the row field in positive and negated Boolean predicates", async () => {
    const fixture = new URL(
      "./fixtures/quantified-inventory.tsx",
      import.meta.url,
    );
    for (
      const [predicate, expected] of [["row.reviewed", true], [
        "!row.reviewed",
        false,
      ]] as const
    ) {
      await withSource(
        (source) =>
          source.replace(
            'instruments.some((row) => "available" === row.status)',
            `instruments.filter((row) => "available" === row.status && ${predicate}).length > 0`,
          ),
        (path) => {
          const result = compilePattern(path);
          assert(
            result.ok,
            result.ok ? undefined : JSON.stringify(result.diagnostics),
          );
          assertEquals(result.plan.view.someAvailable, {
            $: "lt",
            left: 0,
            right: {
              $: "count",
              rows: {
                $: "rows",
                table: "instruments",
                where: { status: "available", reviewed: expected },
              },
            },
          });
        },
        fixture,
      );
    }
    await withSource(
      (source) =>
        source.replace(
          "instruments.every((row) => row.reviewed)",
          "instruments.every((row) => !row.status)",
        ),
      (path) => {
        const result = compilePattern(path);
        assert(
          !result.ok &&
            result.diagnostics.some(({ message }) =>
              message.includes("Boolean row field")
            ),
        );
      },
      fixture,
    );
  });

  const bookingsSource = new URL(
    "../../../row-patterns/samples/room-bookings.ts",
    import.meta.url,
  );

  it("lowers a correlated filter length to a grouped parent projection", async () => {
    for (
      const [comparison, expectedRight, expectedLeft] of [
        ["booking.roomCode === room.code", "roomCode", "code"],
        ["room.code === booking.roomCode", "roomCode", "code"],
        ["booking.roomCode === rowKey(room)", "roomCode", "$key"],
      ]
    ) {
      await withSource(
        (source) =>
          source.replace("booking.roomCode === room.code", comparison),
        (path) => {
          const result = compilePattern(path);
          assert(result.ok, JSON.stringify(result));
          assertEquals(result.plan.view.rooms, {
            $: "summarizeRows",
            left: { table: "rooms", key: expectedLeft },
            right: { table: "reservations", key: expectedRight },
            columns: { room: "name" },
            aggregates: { bookings: { op: "count" } },
            limit: 20,
          });
        },
        bookingsSource,
      );
    }
  });

  it("diagnoses unbounded and unsupported correlated counts at their source", async () => {
    for (
      const [before, after, diagnostic] of [
        [".slice(0, 20)", "", "literal slice limit"],
        [
          "booking.roomCode === room.code",
          "booking.roomCode === room.code && booking.attendee !== ''",
          "one strict comparison",
        ],
        ["$key: rowKey(room),", "", "Project rowKey"],
      ]
    ) {
      await withSource(
        (source) =>
          source.replace("$key: string;", "$key?: string;").replace(
            before,
            after,
          ),
        (path) => {
          const result = compilePattern(path);
          assert(!result.ok);
          assert(
            result.diagnostics.some(({ message }) =>
              message.includes(diagnostic)
            ),
            JSON.stringify(result.diagnostics),
          );
        },
        bookingsSource,
      );
    }
  });

  it("lowers count and numeric folds over one matching-row binding", async () => {
    const source = new URL(
      "../../../row-patterns/samples/room-utilization.tsx",
      import.meta.url,
    );
    const result = compilePattern(fromFileUrl(source));
    assert(result.ok, JSON.stringify(result));
    assertEquals(result.plan.view.utilization, {
      $: "summarizeRows",
      left: { table: "rooms", key: "code" },
      right: { table: "reservations", key: "roomCode" },
      columns: { room: "name" },
      aggregates: {
        bookings: { op: "count" },
        occupied: { op: "sum", field: "seats" },
        smallest: { op: "min", field: "seats" },
        largest: { op: "max", field: "seats" },
      },
      limit: 20,
    });
    await withSource(
      (source) =>
        source.replace("total + row.seats, 0", "total + row.seats, 2"),
      (path) => {
        const rejected = compilePattern(path);
        assert(!rejected.ok);
        assert(
          rejected.diagnostics.some(({ message }) =>
            message.includes("Sum one Integer field from zero")
          ),
          JSON.stringify(rejected.diagnostics),
        );
      },
      source,
    );
  });

  it("lowers authored collection and event behavior", () => {
    const result = compilePattern(fromFileUrl(fixture));
    assert(result.ok, JSON.stringify(result));
    assertEquals(result.plan.tables, {
      messages: {
        fields: { issuer: "string", text: "string" },
        write: "issuer",
        read: "all",
      },
    });
    assertEquals(result.plan.events.send[1], {
      op: "put",
      table: "messages",
      key: { $: "key", parts: [{ $: "actor" }, { $: "eventId" }] },
      fields: { text: { $: "arg", name: "text" } },
    });
  });

  it("retains exact authoring source and typed checklist form inputs", async () => {
    const source = new URL(
      "../../../row-patterns/samples/checklist.tsx",
      import.meta.url,
    );
    const result = compilePattern(fromFileUrl(source));
    assert(result.ok, JSON.stringify(result));
    assertEquals(result.source, await Deno.readTextFile(source));
    assertEquals(result.verbInputs, {
      add: { args: { title: { type: "string", required: true } } },
      check: {
        args: {
          id: { type: "string", required: true },
          done: { type: "boolean", required: true },
        },
      },
    });
  });

  it("reports incompatible relation access at its source", async () => {
    const source = new URL(
      "../../../row-patterns/samples/checklist.tsx",
      import.meta.url,
    );
    for (const read of ["self", "issuer"]) {
      await withSource(
        (text) =>
          text.replace(
            'LocalRelation<Item, "writer">',
            `LocalRelation<Item, "writer", "${read}">`,
          ),
        (file) => {
          const result = compilePattern(file);
          assert(!result.ok);
          assertEquals(
            result.diagnostics[0].message,
            `Use ${read} writes with ${read} reads`,
          );
        },
        source,
      );
    }
  });

  it("rejects unsupported template tags, attributes, and missing occurrence keys", async () => {
    const source = new URL(
      "../../../row-patterns/samples/checklist.tsx",
      import.meta.url,
    );
    for (
      const [change, message] of [
        [
          (source: string) =>
            source.replace("<h2>", "<script>").replace("</h2>", "</script>"),
          "Unsupported template element",
        ],
        [
          (source: string) => source.replace("<h2>", '<h2 title="unexpected">'),
          "Unsupported or duplicate template attribute",
        ],
        [
          (source: string) => source.replace(" key={item.$key}", ""),
          "A mapped template item requires key={row.$key}",
        ],
      ] as const
    ) {
      await withSource(change, (file) => {
        const result = compilePattern(file);
        assert(!result.ok);
        assertEquals(result.diagnostics[0].code, "Unsupported");
        assertEquals(result.diagnostics[0].message, message);
      }, source);
    }
  });

  it("emits the locked loopback site only from an explicit public opt-in", async () => {
    const source = new URL("./fixtures/loopback-effect.tsx", import.meta.url);
    const lock = parseFieldLock(JSON.parse(
      await Deno.readTextFile(
        new URL("./fixtures/loopback-effect.lock.json", import.meta.url),
      ),
    ));
    const unlocked = compilePattern(fromFileUrl(source));
    assert(!unlocked.ok);
    assertEquals(
      unlocked.diagnostics[0].message,
      "Lock the effect site in send before emitting a plan",
    );
    const compiled = compilePattern(fromFileUrl(source), lock);
    assert(compiled.ok, JSON.stringify(compiled));
    const root = compiled.template?.[0];
    assert(root && typeof root === "object" && "children" in root);
    assertEquals(root.children.at(-1), {
      tag: "p",
      attrs: { "aria-label": "Loopback response", role: "status" },
      children: [{ effectText: "send" }],
    });
    await withSource(
      (text) =>
        text.replace("scheduleLoopback(message);", "").replace(
          "  scheduleLoopback,\n",
          "",
        ),
      (path) => {
        const result = compilePattern(path, lock);
        assert(!result.ok);
        assertEquals(
          result.diagnostics[0].message,
          "Bind each scheduled loopback verb to at most one response slot",
        );
      },
      source,
    );
    const effect = lock.declarations?.find(({ path }) => path[0] === "effect");
    assert(effect);
    assertEquals(compiled.plan.events.send.at(-1), {
      op: "schedule",
      sink: "loopback",
      site: effect.id,
      payload: { $: "trim", value: { $: "arg", name: "text" } },
    });
    await withSource(
      (text) =>
        text.replace(
          "scheduleLoopback(message);",
          "if (message !== '') scheduleLoopback(message);",
        ).replace("{effectText(verbs.send)}", "response")
          .replace("  effectText,\n", ""),
      (path) => {
        const invalid = compilePattern(path, lock);
        assert(!invalid.ok);
        assertEquals(invalid.diagnostics[0].code, "FieldLock");
        assert(invalid.diagnostics[0].message.includes("top level"));
      },
      source,
    );
  });

  it("preserves issuer-only scope and conditional writes", () => {
    const source = new URL("./fixtures/private-drafts.ts", import.meta.url);
    const result = compilePattern(fromFileUrl(source));
    assert(result.ok, JSON.stringify(result));
    assertEquals(result.plan.tables.drafts.read, "issuer");
    assertEquals(result.plan.events.save[0].op, "if");
  });

  it("refuses to expose a runtime principal as a plain value", async () => {
    await withSource(
      (source) =>
        source.replace("count: messages.length,", "count: viewer as never,"),
      (path) => {
        const result = compilePattern(path);
        assert(!result.ok);
        assertEquals(result.diagnostics[0].code, "Unsupported");
      },
    );
  });

  it("resolves aliased imports and renamed bindings independently of declaration order", async () => {
    const baseline = compilePattern(fromFileUrl(fixture));
    assert(baseline.ok, JSON.stringify(baseline));
    await withSource((source) => {
      const beginning = source.indexOf("interface Message");
      const handler = source.indexOf("const submit");
      return source.slice(0, beginning)
        .replace("handler,", "handler as onEvent,")
        .replace("pattern,", "pattern as compose,") +
        source.slice(handler, source.indexOf("export default"))
          .replace("const submit = handler", "const renamed = onEvent")
          .replace(/event\.text/, "input.text")
          .replace("(event,", "(input,") +
        source.slice(beginning, handler) +
        source.slice(source.indexOf("export default"))
          .replace("pattern<", "compose<")
          .replace("submit({ messages })", "renamed({ messages })");
    }, (path) => {
      const result = compilePattern(path);
      assert(result.ok, JSON.stringify(result));
      assertEquals(result.plan, baseline.plan);
      assertEquals(result.collections, baseline.collections);
      assertEquals(result.verbInputs, baseline.verbInputs);
    });
  });

  it("compiles a pure helper by symbol regardless of its name or placement", async () => {
    const source = new URL(
      "../../../row-patterns/playable/fabrichat.tsx",
      import.meta.url,
    );
    const baseline = compilePattern(fromFileUrl(source));
    assert(baseline.ok, JSON.stringify(baseline));
    await withSource((text) => {
      const declaration =
        "const cleanText = (value: string): string => value.trim();";
      assert(text.includes(declaration));
      return text.replace(declaration, "").replaceAll(
        "cleanText(",
        "normalizeText(",
      ) +
        "\n" + declaration.replace("cleanText", "normalizeText") + "\n";
    }, (path) => {
      const result = compilePattern(path);
      assert(result.ok, JSON.stringify(result));
      assertEquals(result.plan, baseline.plan);
      assertEquals(result.collections, baseline.collections);
      assertEquals(result.verbInputs, baseline.verbInputs);
    }, source);
  });

  it("lowers guarded helpers in both a handler and a projected row", () => {
    const source = new URL("./fixtures/shipment-status.ts", import.meta.url);
    const result = compilePattern(fromFileUrl(source));
    assert(result.ok, JSON.stringify(result));
    assertEquals(result.plan.events.update, [{
      op: "put",
      key: { $: "arg", name: "tracking" },
      table: "shipments",
      fields: {
        status: {
          $: "if",
          test: { $: "arg", name: "cancelled" },
          then: "cancelled",
          else: {
            $: "if",
            test: { $: "arg", name: "delivered" },
            then: "delivered",
            else: "in-transit",
          },
        },
      },
    }]);
  });

  it("rejects duplicate scalar case labels at their source", async () => {
    const source = new URL("./fixtures/shipment-status.ts", import.meta.url);
    await withSource(
      (text) => text.replace('case "delivered":', 'case "cancelled":'),
      (path) => {
        const result = compilePattern(path);
        assert(!result.ok);
        assert(
          JSON.stringify(result).includes("Use distinct scalar case labels"),
        );
      },
      source,
    );
  });

  it("refuses a mutation in a guarded scalar helper", async () => {
    const source = new URL("./fixtures/shipment-status.ts", import.meta.url);
    await withSource(
      (text) =>
        text.replace(
          "  if (cancelled)",
          "  delivered = false;\n  if (cancelled)",
        ),
      (path) => {
        const result = compilePattern(path);
        assert(!result.ok);
        assert(JSON.stringify(result).includes("Use Boolean guards"));
      },
      source,
    );
  });

  it("refuses implicit case fallthrough in a writing handler", async () => {
    const source = new URL("./fixtures/shipment-status.ts", import.meta.url);
    await withSource(
      (text) =>
        text.replace(
          '      break;\n    case "delivered":',
          '    case "delivered":',
        ),
      (path) => {
        const result = compilePattern(path);
        assert(!result.ok);
        assert(
          result.diagnostics.some(({ message }) =>
            message.includes("break or throw")
          ),
        );
      },
      source,
    );
  });

  it("refuses to interpolate a whole row into a label", async () => {
    const source = new URL("./fixtures/catalog-labels.ts", import.meta.url);
    await withSource(
      (text) => text.replace("${row.text} ·", "${row} ·"),
      (path) => {
        const result = compilePattern(path);
        assert(!result.ok);
        assert(
          JSON.stringify(result).includes(
            "Interpolate a string, number, Boolean, or null",
          ),
        );
      },
      source,
    );
  });

  it("refuses unpaired surrogate literals in installed row strings", async () => {
    const source = new URL("./fixtures/catalog-labels.ts", import.meta.url);
    await withSource(
      (text) =>
        text.replace('row.text.includes(":")', 'row.text.includes("\\uD800")'),
      (path) => {
        const result = compilePattern(path);
        assert(!result.ok);
        assert(JSON.stringify(result).includes("well-formed Unicode literals"));
      },
      source,
    );
  });

  it("lowers the named Integer field used to order authored messages", () => {
    const source = new URL(
      "../../../row-patterns/playable/fabrichat.tsx",
      import.meta.url,
    );
    const result = compilePattern(fromFileUrl(source));
    assert(result.ok, JSON.stringify(result));
    assertEquals(result.plan.tables.messages.fields.sequence, "integer");
    assertEquals(result.plan.view.messages, {
      $: "rows",
      table: "messages",
      project: ["$key", "issuer", "text", "replyTo"],
      sort: [{ field: "sequence" }],
    });
  });

  it("rejects inherited properties on a row returned by find", async () => {
    const source = new URL(
      "../../../row-patterns/playable/fabrichat.tsx",
      import.meta.url,
    );
    await withSource(
      (text) =>
        text.replace(
          'require(root.replyTo === "");',
          "require(root.toString === root.toString);",
        ),
      (path) => {
        const result = compilePattern(path);
        assert(!result.ok);
        assertEquals(
          result.diagnostics[0].message,
          "Read a declared field on this row",
        );
      },
      source,
    );
  });

  it("refuses unsupported expressions without a partial plan", async () => {
    await withSource(
      (source) =>
        source.replace("count: messages.length,", "count: Date.now(),"),
      (path) => {
        const result = compilePattern(path);
        assert(!result.ok);
        assertEquals(result.diagnostics.length, 1);
        const [diagnostic] = result.diagnostics;
        const line =
          Deno.readTextFileSync(path).split("\n")[diagnostic.line - 1];
        assertEquals(line.slice(diagnostic.column - 1), "Date.now(),");
        assertEquals(diagnostic.code, "ClockOrRandomness");
      },
    );
  });

  it("reports all excluded operations with their declaration even beside a type error", async () => {
    const extra = [
      "const clock = Date.now;",
      "const local = { random: () => 5 };",
      "function checkInputs(value: string) {",
      "  const unrelated: number = value;",
      "  local.random();",
      '  try { clock(); Math.random(); value.localeCompare("x"); } catch {}',
      "  setTimeout(() => new Date(), 1);",
      "  return unrelated;",
      "}",
    ];
    await withSource((source) => extra.join("\n") + "\n" + source, (path) => {
      const result = compilePattern(path);
      assert(!result.ok);
      assert(result.diagnostics.some(({ code }) => code === "TS2322"));
      assertEquals(
        result.diagnostics.filter((d) => d.construct).map((
          d,
        ) => [d.line, d.code, d.construct]),
        [
          [6, "OutsideLanguage", "try"],
          [6, "ClockOrRandomness", "Date.now"],
          [6, "ClockOrRandomness", "Math.random"],
          [6, "UnsupportedMethod", "String.localeCompare"],
          [7, "ClockOrRandomness", "setTimeout"],
          [7, "ClockOrRandomness", "Date()"],
        ],
      );
    });
  });

  it("captures the original stock when a conditional write precedes a later read", async () => {
    const source = new URL("./fixtures/stock-adjustment.ts", import.meta.url);
    await withSource(
      (text) =>
        text.replace(
          'stock.putKey("notebook", { units: event.units });',
          'if (event.units > 0) { stock.putKey("notebook", { units: event.units }); }',
        ),
      (path) => {
        const compiled = compilePattern(path);
        assert(compiled.ok, JSON.stringify(compiled));
        const steps = compiled.plan.events.restock;
        assertEquals(steps[0].op, "capture");
        assertEquals(steps[1].op, "if");
        assertEquals(steps[2].op, "capture");
      },
      source,
    );
  });

  it("preserves fractional values selected in nested conditional locals", async () => {
    const source = new URL("./fixtures/route-planning.tsx", import.meta.url);
    await withSource(
      (text) =>
        text.replace(
          "const ratio = event.minutes / event.interval;",
          "const ratio = event.minutes > 0 ? (event.interval > 1 ? event.minutes / event.interval : 0) : 1;",
        )
          .replace(
            "require(Number.isNaN(ratio) === false);",
            "require(ratio < 3);",
          ),
      (path) => {
        const compiled = compilePattern(path);
        assert(compiled.ok, JSON.stringify(compiled));
        const comparison =
          compiled.plan.events.plan.filter((step) => step.op === "require")[1];
        assertEquals(comparison.test, {
          $: "numberMath",
          method: "lt",
          args: [{ $: "local", slot: 0 }, 3],
        });
      },
      source,
    );
  });

  it("captures stock before its write and reads the staged row in a later slot", () => {
    const source = new URL("./fixtures/stock-adjustment.ts", import.meta.url);
    const result = compilePattern(fromFileUrl(source));
    assert(result.ok, JSON.stringify(result));
    const steps = result.plan.events.restock;
    assertEquals(steps.map(({ op }) => op), [
      "capture",
      "put",
      "capture",
      "require",
      "put",
    ]);
    const history = steps.at(-1);
    assert(history?.op === "put");
    assertEquals(history.fields, {
      before: { $: "local", slot: 0 },
      after: { $: "local", slot: 1 },
    });
  });

  it("lowers whole relation loops and refuses truncated iteration sources", async () => {
    const source = new URL("./fixtures/warehouse-reset.ts", import.meta.url);
    const result = compilePattern(fromFileUrl(source));
    assert(result.ok, JSON.stringify(result));
    const loop = result.plan.events.clearHolds[0];
    assert(loop.op === "each");
    assertEquals(loop.table, "bins");
    const branch = loop.steps[0];
    assert(branch.op === "if");
    const rowWrite = branch.then.at(-1);
    assert(rowWrite?.op === "put");
    assertEquals(rowWrite.key, { $: "item", field: "$key" });
    await withSource(
      (text) =>
        text.replace(
          "of bins.toSorted(compareRowKeys)",
          "of bins.toSorted(compareRowKeys).slice(0, 1)",
        ),
      (path) => {
        const invalid = compilePattern(path);
        assert(!invalid.ok);
        assert(
          JSON.stringify(invalid).includes(
            "Iterate one complete local relation",
          ),
        );
      },
      source,
    );
  });

  it("checks Object.assign fields against the held row even without a contextual patch type", async () => {
    const source = new URL("./fixtures/parcel-queue.ts", import.meta.url);
    await withSource(
      (text) =>
        text.replace(
          "attempts: held.attempts + 1,",
          "attempts: event.destination,",
        ).replace("} satisfies Partial<Parcel>", "}"),
      (path) => {
        const result = compilePattern(path);
        assert(
          !result.ok &&
            result.diagnostics.some(({ message }) =>
              message.includes("held row field type")
            ),
        );
      },
      source,
    );
  });

  it("requires a built-in Error with a bounded literal reason", async () => {
    const source = new URL("./fixtures/parcel-queue.ts", import.meta.url);
    for (
      const expression of [
        "new Error(event.key)",
        'new Error("")',
        'new Error("' + "💙".repeat(129) + '")',
        'new TypeError("Invalid")',
      ]
    ) {
      await withSource(
        (text) => text.replace('new Error("Enter a destination")', expression),
        (path) => {
          const result = compilePattern(path);
          assert(
            !result.ok &&
              result.diagnostics.some(({ message }) =>
                message.includes("built-in Error")
              ),
          );
        },
        source,
      );
    }
  });

  it("writes only a guarded held field using its original keyed lookup", async () => {
    const source = new URL("./fixtures/parcel-queue.ts", import.meta.url);
    const result = compilePattern(fromFileUrl(source));
    assert(result.ok, JSON.stringify(result));
    const key = { $: "arg", name: "key" };
    assertEquals(result.plan.events.retry, [{
      op: "if",
      test: { $: "exists", table: "parcels", key },
      then: [{
        op: "put",
        table: "parcels",
        key,
        fields: {
          attempts: {
            $: "add",
            left: { $: "get", table: "parcels", key, field: "attempts" },
            right: { $: "arg", name: "additional" },
          },
        },
      }],
      else: [],
    }]);
    await withSource(
      (text) =>
        text.replace(
          "if (held !== undefined) {\n    held.attempts += event.additional;\n  }",
          "{\n    held!.attempts += event.additional;\n  }",
        ),
      (path) => {
        const invalid = compilePattern(path);
        assert(!invalid.ok);
        assert(
          JSON.stringify(invalid).includes(
            "Assign a declared field on a held row",
          ),
        );
      },
      source,
    );
    await withSource(
      (text) =>
        text.replace(
          "held.attempts += event.additional;",
          "let { attempts } = held;\n    attempts += event.additional;",
        ),
      (path) => assert(!compilePattern(path).ok),
      source,
    );
    await withSource(
      (text) =>
        text.replace(
          "rowKey(parcel) === event.key",
          'rowKey(parcel) === parcels.field(event.key, "destination")!',
        ),
      (path) => {
        const invalid = compilePattern(path);
        assert(!invalid.ok);
        assert(
          JSON.stringify(invalid).includes(
            "Find this row by a literal or event key",
          ),
        );
      },
      source,
    );
  });

  it("inlines keyed checks and writes in each calling handler's flow", () => {
    const source = fromFileUrl(
      new URL("./fixtures/inventory-helpers.ts", import.meta.url),
    );
    const result = compilePattern(source);
    assert(result.ok, JSON.stringify(result));
    const get = {
      $: "get",
      table: "stock",
      key: { $: "arg", name: "key" },
      field: "units",
    };
    assertEquals(result.plan.events.restock[2], { op: "capture", value: get });
    for (const event of ["restock", "ship"]) {
      const steps = result.plan.events[event];
      const firstWrite = steps.findIndex(({ op }) => op === "put");
      assert(
        firstWrite > 0 &&
          steps.slice(0, firstWrite).some(({ op }) => op === "require"),
      );
      assertEquals(
        steps.flatMap((step) => step.op === "put" ? [step.table] : []),
        ["stock", "history"],
      );
    }

    const report = analyzePatternFlows(source, (bytes) => {
      const { pairs } = JSON.parse(new TextDecoder().decode(bytes));
      return new TextEncoder().encode(JSON.stringify({
        ok: true,
        verdicts: pairs.map(() => "allowed"),
      }));
    });
    assert(report.ok, JSON.stringify(report));
    for (const event of ["restock", "ship"]) {
      const site = report.sites.find((entry) =>
        entry.event === event && entry.target === "history.before"
      );
      assert(site);
      assert(
        site.influences.some((read) =>
          read.kind === "control" && read.read === "stock"
        ),
      );
      assert(
        site.influences.some((read) =>
          read.kind === "value" && read.read === "stock.units"
        ),
      );
    }
  });

  it("refuses recursive and reactive writing helpers", async () => {
    const source = new URL("./fixtures/inventory-helpers.ts", import.meta.url);
    await withSource(
      (text) =>
        text.replace("  require(bins.hasKey(key));", "  checkBin(bins, key);"),
      (path) => {
        const result = compilePattern(path);
        assert(!result.ok);
        assert(JSON.stringify(result).includes("Use a non-recursive helper"));
      },
      source,
    );
    await withSource(
      (text) =>
        text.replace(
          "export default pattern<Warehouse, View>(({ stock, history }) => ({",
          'export default pattern<Warehouse, View>(({ stock, history }) => { const attempt = checkBin(stock, "notebook"); return ({',
        ).replace(/\}\)\);\s*$/, "}); });"),
      (path) => {
        const result = compilePattern(path);
        assert(!result.ok);
        assert(JSON.stringify(result).includes("only as a handler statement"));
      },
      source,
    );
  });

  it("bounds expansion of an acyclic writing-helper call graph", async () => {
    const source = new URL("./fixtures/inventory-helpers.ts", import.meta.url);
    const declarations = [
      "function proof0(_bins: Shelves): void { require(true); }",
      ...Array.from(
        { length: 8 },
        (_, index) =>
          `function proof${
            index + 1
          }(bins: Shelves): void { proof${index}(bins); proof${index}(bins); }`,
      ),
    ];
    await withSource(
      (text) =>
        text.replace(
          "function checkBin",
          `${declarations.join("\n")}\nfunction checkBin`,
        )
          .replace(
            "  require(bins.hasKey(key));",
            "  proof8(bins); require(bins.hasKey(key));",
          ),
      (path) => {
        const result = compilePattern(path);
        assert(!result.ok);
        assert(
          JSON.stringify(result).includes(
            "at most 128 checking or writing helper calls",
          ),
        );
      },
      source,
    );
  });

  it("keeps array element types and optional fields in the verified event schema", () => {
    const source = fromFileUrl(
      new URL("./fixtures/catalog-adjustments.ts", import.meta.url),
    );
    const result = compilePattern(source);
    assert(result.ok, JSON.stringify(result));
    assertEquals(result.plan.eventInputs, {
      apply: {
        batch: {
          required: true,
          shape: {
            type: "record",
            fields: {
              changes: {
                required: true,
                shape: {
                  type: "array",
                  items: {
                    type: "record",
                    fields: {
                      sku: { required: true, shape: { type: "string" } },
                      delta: { required: true, shape: { type: "integer" } },
                      memo: { required: false, shape: { type: "string" } },
                    },
                  },
                },
              },
            },
          },
        },
      },
    });
    const loop = result.plan.events.apply[0];
    assert(loop.op === "eachInput");
    assertEquals(loop.source, { $: "input", arg: "batch", path: ["changes"] });
    const write = loop.steps.at(-1);
    assert(write?.op === "put");
    assertEquals(write.fields.memo, {
      $: "if",
      test: { $: "inputPresent", path: ["memo"] },
      then: { $: "input", path: ["memo"] },
      else: { $: "local", slot: 1 },
    });
  });

  it("binds nested event and loop fields to the same input paths as direct reads", async () => {
    const path = fromFileUrl(
      new URL("./fixtures/catalog-adjustments.ts", import.meta.url),
    );
    const source = await Deno.readTextFile(path);
    const result = compilePattern(path);
    assert(result.ok, JSON.stringify(result));
    const direct = source.replace(
      "({ batch: { changes } }, { stock })",
      "(event, { stock })",
    )
      .replace(
        "const { sku: key, delta, memo: replacement } of changes",
        "const part of event.batch.changes",
      )
      .replaceAll("stock.field(key,", "stock.field(part.sku,")
      .replace("previous + delta", "previous + part.delta")
      .replace(
        "stock.putKey(key, { units, memo: replacement",
        "stock.putKey(part.sku, { units, memo: part.memo",
      );
    const intersected = source.replace(
      "interface Apply {\n  batch: Batch;\n}",
      "type Apply = { batch: Batch } & { note?: string };",
    );
    assert(intersected !== source);
    await withSource(() => intersected, (file) => {
      const typed = compilePattern(file);
      assert(typed.ok, JSON.stringify(typed));
      assertEquals(typed.plan.events, result.plan.events);
      assertEquals(typed.plan.eventInputs?.apply.note, {
        required: false,
        shape: { type: "string" },
      });
    });
    await withSource(() => direct, (file) => {
      const other = compilePattern(file);
      assert(other.ok, JSON.stringify(other));
      assertEquals(other.plan, result.plan);
    });
    await withSource(
      () =>
        source.replace(
          "memo: replacement } of",
          'memo: replacement = "none" } of',
        ),
      (file) => {
        const failed = compilePattern(file);
        assert(!failed.ok);
        assert(
          failed.diagnostics.some(({ message }) =>
            message.includes("without a rest or default")
          ),
        );
      },
    );
  });

  it("lowers exhaustive handler switches on a closed event variant", async () => {
    const source = fromFileUrl(
      new URL("./fixtures/catalog-commands.ts", import.meta.url),
    );
    const result = compilePattern(source);
    assert(result.ok, JSON.stringify(result));
    const shape = result.plan.eventInputs?.apply.change.shape;
    assert(shape?.type === "tagged");
    assertEquals(shape.tag, "kind");
    assertEquals(Object.keys(shape.variants).sort(), ["label", "recount"]);
    assertEquals(Object.keys(shape.variants.recount).sort(), ["sku", "units"]);
    assertEquals(Object.keys(shape.variants.label).sort(), ["memo", "sku"]);
    const [branch] = result.plan.events.apply;
    assertEquals(branch.op, "if");
    const text = await Deno.readTextFile(source);
    const start = text.indexOf('case "label":');
    const end = text.indexOf("break;", start) + "break;".length;
    assert(start >= 0 && end > start);
    await withSource(
      () => text.slice(0, start) + text.slice(end),
      (file) => {
        const failed = compilePattern(file);
        assert(!failed.ok);
        assert(
          failed.diagnostics.some(({ message }) =>
            message.includes("Cover every declared event variant")
          ),
        );
      },
    );
  });

  it("keeps nullability independent of optional presence in input records", () => {
    const source = fromFileUrl(
      new URL("./fixtures/catalog-notes.ts", import.meta.url),
    );
    const result = compilePattern(source);
    assert(result.ok, JSON.stringify(result));
    const stock = result.plan.eventInputs?.annotate.batch.shape;
    assert(stock?.type === "record");
    const notes = stock.fields.notes.shape;
    assert(notes.type === "array" && notes.items.type === "record");
    assertEquals(notes.items.fields, {
      sku: { required: true, shape: { type: "string" } },
      memo: { required: false, shape: { type: "string", nullable: true } },
      limit: { required: false, shape: { type: "integer", nullable: true } },
      checked: { required: false, shape: { type: "boolean", nullable: true } },
    });
  });

  it("requires the held statement to belong to the collection being changed", async () => {
    const other = `
      import { handler, pattern, type PerSpace, type Statement, type Verb } from "@commonfabric/pattern-language";
      import { rowKey } from "@commonfabric/pattern-language/prototype";
      interface Note extends Statement { text: string }
      interface State { notes: PerSpace<Note[]>; others: PerSpace<Note[]> }
      interface Output { retract: Verb<{ key: string }> }
      const retract = handler<{ key: string }, State>((event, { notes, others }) => {
        const note = notes.find(row => rowKey(row) === event.key);
        if (note !== undefined) others.remove(note);
      });
      export default pattern<State, Output>(({ notes, others }) => ({ retract: retract({ notes, others }) }));
    `;
    await withSource(() => other, (file) => {
      const result = compilePattern(file);
      assert(!result.ok);
      assert(
        result.diagnostics.some(({ message }) =>
          message.includes("collection where it was found")
        ),
        JSON.stringify(result),
      );
    });
  });

  it("reports a TypeScript error before running the lowering", async () => {
    await withSource(
      (source) => source.replace("count: messages.length,", 'count: "bad",'),
      (path) => {
        const result = compilePattern(path);
        assert(!result.ok);
        assert(result.diagnostics.some(({ code }) => code.startsWith("TS")));
      },
    );
  });
});
