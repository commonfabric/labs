import { test } from "@commonfabric/test-support/test";
import { assert, assertEquals, assertNotEquals } from "@std/assert";
import { join } from "@std/path";
import { evolveChildSites, renameChildSite } from "../src/child-sites.ts";
import { compilePattern } from "../src/compile.ts";
import { createFieldLock, parseFieldLock } from "../src/field-lock.ts";

const samples = new URL("../../../row-patterns/samples/", import.meta.url);

test("child identities follow declarations through aliasing and explicit renames", async () => {
  const source = await Deno.readTextFile(
    new URL("occurrence-items.tsx", samples),
  );
  const child = await Deno.readTextFile(
    new URL("occurrence-card.child.tsx", samples),
  );
  const lock = parseFieldLock(JSON.parse(
    await Deno.readTextFile(new URL("occurrence-items.lock.json", samples)),
  ));
  const [site] = lock.childSites!;
  const directory = await Deno.makeTempDir();
  try {
    const parent = join(directory, "occurrence-items.tsx");
    const writeParent = (text: string) => Deno.writeTextFile(parent, text);
    await Deno.writeTextFile(
      join(directory, "occurrence-card.child.tsx"),
      child,
    );
    await writeParent(source);
    const original = compilePattern(parent, lock);
    assert(original.ok, JSON.stringify(original));
    assertEquals(original.childApplications[0].path, [
      "shown",
      "occurrence-card.child.tsx",
      "Card",
    ]);
    await writeParent(
      "\n\n" + source.replace("  Card,", "  Card as Alternate,")
        .replace("<Card ", "<Alternate "),
    );
    const alias = compilePattern(parent, lock);
    assert(alias.ok, JSON.stringify(alias));
    assertEquals(alias.template, original.template);

    await writeParent(source.replace(
      "{view.shown.map((item) => <Card key={item.$key} item={item} />)}",
      "{view.shown.map((item) => <Card key={item.$key} item={item} />)}\n" +
        "{view.shown.map((item) => <Card key={item.$key} item={item} />)}",
    ));
    const duplicate = compilePattern(parent, lock);
    assert(!duplicate.ok);
    assert(
      duplicate.diagnostics[0].message.includes("Ambiguous child application"),
    );

    await Deno.writeTextFile(
      join(directory, "renamed.child.tsx"),
      child.replace("const Card", "const Renamed"),
    );
    await writeParent(
      source.replaceAll("Card", "Renamed")
        .replace("occurrence-card.child.tsx", "renamed.child.tsx"),
    );
    const missed = compilePattern(parent, lock);
    assert(!missed.ok);
    assert(missed.diagnostics[0].message.includes("has no locked identity"));
    const evolved = renameChildSite(lock, site.path, [
      "shown",
      "renamed.child.tsx",
      "Renamed",
    ]);
    const renamed = compilePattern(parent, evolved);
    assert(renamed.ok, JSON.stringify(renamed));
    assertEquals(renamed.plan, original.plan);
    assertEquals(evolved.childSites![0].id, site.id);
    assertEquals(evolved.childSites![0].site, site.site);
    assertEquals(evolved.childSites![0].previousPaths, [site.path]);

    const retired = await evolveChildSites([], lock, false);
    const restoredSource = await evolveChildSites(
      original.childApplications,
      retired,
      false,
    );
    assertEquals(restoredSource.childSites![0], { ...site, retired: true });
    assertNotEquals(restoredSource.childSites![1].id, site.id);
    const fresh = await createFieldLock(original.plan, "fresh lineage");
    const minted = await evolveChildSites(
      original.childApplications,
      fresh,
      false,
    );
    assertNotEquals(minted.childSites![0].id, site.id);
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});
