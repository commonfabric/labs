/** Installs the survey's source modules through signed directory operations. */

import { fromFileUrl, join } from "@std/path";

import {
  createPlanLockForTestingOnly as createPlanLock,
  parsePlanLockForTestingOnly as parsePlanLock,
  serializePlanLockForTestingOnly as serializePlanLock,
} from "@commonfabric/pattern-language/for-testing-only";

import { root } from "../../integration/browser.ts";
import { createSpace } from "../../integration/directory.ts";
import { formatAddress } from "../../src/address/mod.ts";
import { RowDriver } from "../../src/driver/mod.ts";
import { didFromDigest, type SigningKey } from "../../src/identity/mod.ts";
import type { ResultValue } from "../../src/protocol/mod.ts";

/** Entries in scenario order. Only the two importers name a concrete extension. */
export const extensions = [
  "poll",
  "planner",
  "text",
  "task",
  "offer-help",
  "installer",
  "co-sign",
  "note",
  "quote",
  "document",
  "link",
  "secret",
  "restricted-poll",
  "announcement",
  "image",
  "checklist",
  "whisper",
  "task-list",
  "sticker",
];

const survey = fromFileUrl(
  new URL("base/pattern-language/survey/chat-extensions/", root),
);

// An independent caller supplies both uncurried reaction kinds. Compile it
// against the survey modules in the same signed source bundle as its imports.
const publisher =
  `import { handler, type InstanceRef, pattern, type PatternState } from "@commonfabric/pattern-language";
import type { InstallTarget } from "./interfaces.ts";
import { CoSign } from "./co-sign.tsx";
import { Quote } from "./quote.tsx";

interface Input {
  chat: InstanceRef<InstallTarget>;
}

const petition = handler<void, Input>((_, { chat }) => {
  chat.install({name:"Co-sign",kind:CoSign.bind({})});
});
const cite = handler<void, Input>((_, { chat }) => {
  chat.install({name:"Quote",kind:Quote.bind({})});
});

export const Publisher = pattern((state: PatternState<Input>) => ({
  petition: petition(state),
  cite: cite(state),
}));
`;

/** Requests a separate compiler invocation and checks its committed receipt. */
export async function install(
  driver: RowDriver,
  name: string,
  lineage?: string,
) {
  const control = name === "shared-note";
  const dir = name === "helpers"
    ? import.meta.dirname!
    : control
    ? fromFileUrl(new URL("patterns/apps/shared-note/", root))
    : survey;
  const entry = control ? "main.tsx" : name + ".tsx";
  const modules = new Map<string, Uint8Array<ArrayBuffer>>();
  const files = [entry];
  for (const file of files) {
    const bytes = file === "publisher.tsx"
      ? new TextEncoder().encode(publisher)
      : await Deno.readFile(join(dir, file));
    modules.set(file, bytes);
    const source = new TextDecoder().decode(bytes);
    if (file === "chat.tsx") {
      for (const extension of extensions) {
        const symbol = extension.split("-").map((word) =>
          word[0].toUpperCase() + word.slice(1)
        ).join("");
        if (new RegExp("\\b" + symbol + "\\b").test(source)) {
          throw new Error("Chat names the concrete kind " + symbol);
        }
      }
    }
    for (const match of source.matchAll(/from "\.\/([\w.-]+)"/g)) {
      if (!files.includes(match[1])) files.push(match[1]);
    }
  }
  if (name === "chat" && files.join() !== "chat.tsx,interfaces.ts") {
    throw new Error("Unexpected Chat imports");
  }
  const lock = lineage
    ? new TextEncoder().encode(serializePlanLock(createPlanLock(lineage)))
    : undefined;
  const { result } = await driver.save(
    { entry, modules, lock },
    lock ? "update" : "init",
    undefined,
    {
      condition: { kind: "first" },
      clientEventId: crypto.getRandomValues(new Uint8Array(32)).toHex(),
    },
  );
  if (result.kind !== "accepted" || result.outcome.kind !== "committed") {
    throw new Error(entry + " installation failed " + Deno.inspect(result));
  }
  const parsed = parsePlanLock(new TextDecoder().decode(result.lock));
  if (lineage && lineage !== parsed.lineage) {
    throw new Error("Wrong root lineage");
  }
  return {
    name,
    entry,
    files,
    hash: result.planHash,
    links: result.subPlanHashes,
    lock: parsed,
  };
}

/** Verified source and identifiers for one installed root. */
export type Plan = Awaited<ReturnType<typeof install>>;

/** Formats the directory address used by the deployment helper and the CLI. */
export function spaceAddress(url: URL, space: string) {
  return formatAddress({
    authority: {
      host: url.hostname,
      port: url.port ? Number(url.port) : url.protocol === "http:" ? 80 : null,
    },
    space: didFromDigest(Uint8Array.fromHex(space)),
    entity: null,
    tokens: [],
  });
}

/** Creates a space with a reserved lineage and a separate signer for genesis. */
export async function provision(
  url: string,
  identity: string,
  key: SigningKey,
  name = "chat",
  writer?: string,
) {
  const lineage = crypto.getRandomValues(new Uint8Array(32)).toHex();
  const { space } = await createSpace(url, identity, key, lineage, writer);
  const driver = await RowDriver.connectDirectory(url, key, identity, space);
  try {
    const plan = await install(driver, name, lineage);
    return { space, driver, plan };
  } catch (error) {
    await driver.close();
    throw error;
  }
}

/** Builds literal inputs using the compiler's stable exported input IDs. */
export function bindings(
  plan: Plan,
  declaration: string,
  values: Record<string, string | number | string[]>,
) {
  const fields = new Map<number, ResultValue>();
  for (const [name, value] of Object.entries(values)) {
    const id =
      plan.lock.exports.active["input:entry#" + declaration + "." + name];
    if (id === undefined) throw new Error("Missing input " + name);
    fields.set(
      id,
      typeof value === "number"
        ? { kind: "number", value }
        : typeof value === "string"
        ? { kind: "text", value }
        : {
          kind: "array",
          items: value.map((value) => ({ kind: "text", value })),
        },
    );
  }
  return fields;
}
