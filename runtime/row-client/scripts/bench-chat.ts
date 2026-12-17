/** Creates deterministic room history for FabriChat scale fixtures. */

import { join, resolve } from "@std/path";

import { sha256 } from "@commonfabric/content-hash";
import { rows } from "@commonfabric/pattern-language/fabrichat";

import { run } from "../integration/browser.ts";
import { ReviewLabels, templateEvidence } from "../src/trusted/interaction.ts";
import {
  type EventMessage,
  type FirstMessage,
  FrameWriter,
  spaceArguments,
} from "../src/protocol/mod.ts";
import { projectionEdits } from "../src/protocol/rows.ts";
import { encodeSignedGestureEvidence } from "../src/trusted/review.ts";
import type { Demo } from "./bench-fixtures.ts";
import type { SeedRow } from "./bench-install.ts";

// The runtime caps materialized arrays at 4,096 elements. Keep the
// timeline and submit handler on the latest 1,000 messages. The room count
// reads all three older partitions as well, including on every cold open.
export const chatLayout = { history: [3000, 3000, 3000], recent: 1000 };

/** Seeds one body per message and links them in chronological order. */
export function messages(size: number) {
  const data: SeedRow[] = [];
  for (let i = 0; i < size; i++) {
    const part = size === 10000 && i < size - chatLayout.recent
      ? Math.floor(i / chatLayout.history[0])
      : undefined;
    data.push({
      relation: part === undefined ? "bodies" : "oldBodies" + part,
      id: "body" + i,
      singleton: false,
      fields: {
        text: "Message " + (i + 1),
        name: "Anna",
        author: { principal: true },
      },
    }, {
      relation: part === undefined ? "messages" : "history" + part,
      singleton: false,
      fields: {
        room: "studio",
        body: { ref: "body" + i },
        stamp: "10:00",
        sent: i,
        replies: 0,
        edited: false,
        status: "live",
      },
    });
  }
  return data;
}

/** Shared history only. A room and the participants' Homes are separate signed spaces. */
export function roomRows(history: boolean): SeedRow[] {
  return rows.filter((row) =>
    row.relation !== "rooms" &&
    (history || !["messages", "bodies"].includes(row.relation))
  ).map((row) => ({
    ...row,
    // Historical cards retain their previews. A provider fixture's row
    // ID cannot name an installed instance in this new directory.
    fields: row.relation === "cards"
      ? { ...row.fields, item: undefined }
      : row.fields,
    singleton: false,
  }));
}

/** Pins the room title and its delivered labels for a reviewed send. */
export function reviewSend(
  demo: Pick<Demo, "space" | "chat" | "root" | "signers">,
  user: number,
  first: FirstMessage,
) {
  const { root, chat, space, signers } = demo;
  if (!chat) throw new Error("Expected an endorsed room");
  const { instanceId: instance, planHash } = root;
  const {
    send: { verb, template, action },
    session,
    draft,
    editing,
    rows,
    holes,
  } = chat;
  const { positions, seq, subId } = first;
  const view = root.rootViewId;
  const labels = new ReviewLabels();
  labels.apply(first.rows, false);
  const name = String(holes[0]);
  const { column } = chat.title;
  const window = projectionEdits(first.rows, false).find((w) =>
    w.view === view && w.template === 0
  );
  const row = window?.edits.find((e) =>
    e.kind === "update" && e.support === undefined
  );
  const title = row?.kind === "update" && row.fields.get(column)?.value;
  if (chat.title.view !== view || !title || title.kind !== "text") {
    throw new Error("Missing room title");
  }
  const bindings = labels.bindings({
    view,
    template: 0,
    planHash,
    columns: new Map([[name, column]]),
    disclosed: { [name]: title.value },
  });
  if (!bindings) throw new Error("Missing room title labels");
  const encoder = new TextEncoder();
  const disclosure = sha256(
    encoder.encode(JSON.stringify([[name, title.value]])),
  ).toHex();
  const payload = JSON.stringify({
    plan_hash: planHash,
    template_hash: template,
    action_node: action,
    instance,
    owning_row: instance,
    positions: {
      space: Number(positions.space),
      user: positions.user === undefined ? undefined : Number(positions.user),
    },
    disclosed_digest: disclosure,
    user_inputs: {},
    nonce: crypto.getRandomValues(new Uint8Array(32)).toHex(),
    gesture_time: Date.now(),
  });
  const signature = signers.keys[user].sign(
    encoder.encode("cf-gesture\n" + payload),
  );
  const evidence = templateEvidence(
    { seq, bindings },
    { subId, view },
    positions,
    encodeSignedGestureEvidence({ payload, signature }),
    payload,
  );
  return (body: string): EventMessage => {
    const writer = new FrameWriter("payload");
    const row = Uint8Array.fromHex(rows[user]);
    writer.u32(2);
    writer.u8(10);
    writer.u32(session);
    writer.bytes(row);
    writer.u32(draft);
    writer.u8(4);
    writer.text(body);
    writer.u8(10);
    writer.u32(session);
    writer.bytes(row);
    writer.u32(editing);
    writer.u8(0);
    return {
      kind: "event",
      space,
      instance,
      planHash,
      handler: verb,
      arguments: spaceArguments(
        new Map([[0, { kind: "bool", value: false }], [1, {
          kind: "bool",
          value: false,
        }]]),
      ),
      sessionValues: writer.finish(),
      evidence,
      clientEventId: crypto.getRandomValues(new Uint8Array(32)).toHex(),
      createdAtMs: Date.now(),
      dependencies: [],
    };
  };
}

/** Keeps the room and its FabriFile dependency in the same source tree. */
export async function roomEntry(dir: string, count: number) {
  const source = resolve(import.meta.dirname!, "../../../patterns/system");
  if (count === 30) return join(source, "fabrichat/main.tsx");
  const system = join(dir, "patterns/system");
  await Deno.mkdir(system, { recursive: true });
  await run("cp", [
    "-R",
    join(source, "fabrichat"),
    join(source, "fabrifile"),
    system,
  ]);
  const path = join(system, "fabrichat/rows.tsx");
  const text = await Deno.readTextFile(path);
  const setting = "count: PerSession<Default<number, 30>>";
  if (!text.includes(setting)) {
    throw new Error("Unexpected chat window declaration");
  }
  await Deno.writeTextFile(
    path,
    text.replace(setting, setting.replace("30", String(count))),
  );
  return join(system, "fabrichat/main.tsx");
}
