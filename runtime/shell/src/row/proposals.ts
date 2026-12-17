/** Home's reviewed decisions use the exact bundled proposal schema. */

import {
  type DeviceConnection,
  type DeviceIdentity,
  spaceDigest,
} from "@commonfabric/lib-shell/row";
import { encodeSignedGestureEvidence } from "@commonfabric/row-client";
import {
  decodeRows,
  type ResultValue,
  spaceArguments,
} from "@commonfabric/row-client/protocol";

import { action, element } from "./controls.ts";
import { committed, reviewRows } from "./members.ts";

const lineage =
  "51e241fe1c433173f66345bc3cb36b86a3e9ae292d673ada08ac82734337d415";
const planHash =
  "bdef464eb7f59ba2dffe62927190dcf1becfe7e950126d88f64ecbdbb5c78340";
const subscription = 0x7fff_fff0;

function pending(value?: ResultValue) {
  if (value?.kind !== "array") throw new Error("Incomplete proposal list");
  return value.items.map((item) => {
    if (item?.kind !== "record") throw new Error("Incomplete proposal");
    function text(id: number) {
      const field = item?.kind === "record" && item.fields.get(id);
      if (!field || field.kind !== "text") {
        throw new Error("Missing proposal field");
      }
      return field.value;
    }
    return {
      args: text(0),
      delegate: text(1),
      proposalId: text(2),
      status: text(4),
      summary: text(5),
      target: text(6),
      verb: text(7),
    };
  }).filter((row) => row.status === "pending");
}

async function inbox({ driver }: DeviceConnection) {
  const space = await driver.spaceInstance();
  const api = await driver.describe(space);
  for await (const edit of reviewRows(driver, api, space, 9)) {
    const source = edit.fields.get(2)?.value;
    const id = edit.fields.get(1)?.value;
    if (
      source?.kind === "bytes" && source.value.toHex() === lineage &&
      id?.kind === "bytes"
    ) return id.value.toHex();
  }
}

/** Keeps the inbox optional for personal spaces created without Home setup. */
export async function proposalsPanel(
  parent: HTMLElement,
  device: DeviceIdentity,
  connection: DeviceConnection,
) {
  const panel = element("section");
  const { driver } = connection;
  const unavailable = () =>
    panel.replaceChildren(element("p", "Proposals unavailable"));
  parent.append(panel);
  try {
    const instance = await inbox(connection);
    if (!instance) return;
    const api = await driver.describe(instance);
    const view = api.exports.find((e) =>
      e.kind !== "verb" && e.name === "proposals"
    );
    if (
      api.planHash !== planHash || !view || view.kind === "verb" ||
      view.rows.kind !== "record"
    ) {
      return unavailable();
    }
    const column = view.rows.fields[0].id;
    const options = { instance, view: view.id };
    const render = (value?: ResultValue) => {
      const rows = pending(value);
      panel.replaceChildren();
      if (rows.length) panel.append(element("h2", "Pending proposals"));
      for (const proposal of rows) {
        const item = element("article");
        const details = element("pre", JSON.stringify(proposal, null, 2));
        details.style.whiteSpace = "pre-wrap";
        item.append(element("strong", proposal.summary), details);
        for (const name of ["approve", "reject", "expire"]) {
          const verb = api.exports.find((v) =>
            v.kind === "verb" && v.name === name
          );
          if (
            verb?.kind !== "verb" || !verb.needsPerson ||
            verb.callable === "doesNotMeet"
          ) continue;
          action(item, name[0].toUpperCase() + name.slice(1), async () => {
            const settlement = crypto.getRandomValues(new Uint8Array(32))
              .toHex();
            const { proposalId } = proposal;
            const proof = await device.reviewPattern(async () => {
              const reply = await connection.exchange({
                kind: "review",
                requestId: connection.nextRequest(),
                space: spaceDigest(device.principal),
                verbId: verb.id,
                instance,
              });
              if (reply.kind !== "nonce") throw new Error("Review refused");
              const sub = subscription + 1;
              const fresh = await driver.subscribe(sub, undefined, {
                ...options,
                once: true,
              });
              if (
                fresh.kind !== "first" ||
                !Number.isSafeInteger(Number(fresh.positions.space))
              ) throw new Error("Review unavailable");
              const current = decodeRows(fresh, sub, api);
              const edit = current.edits.find((e) => e.kind === "update");
              if (
                current.instance !== instance || current.view !== view.id ||
                !pending(edit?.fields.get(column)?.value).some((row) =>
                  JSON.stringify(row) === JSON.stringify(proposal)
                )
              ) throw new Error("Proposal changed");
              return {
                plan_hash: planHash,
                template_hash: planHash,
                action_node: name + " proposal",
                instance,
                owning_row: instance,
                positions: { space: Number(fresh.positions.space) },
                disclosed_bindings: {},
                inputs: ["proposalId", "settlement"],
                nonce: reply.nonce,
                decision: { values: { proposalId, settlement }, proposal },
              };
            });
            const args = spaceArguments(
              new Map<number, ResultValue>([
                [0, { kind: "text", value: proposalId }],
                [1, { kind: "text", value: settlement }],
              ]),
            );
            committed(
              await driver.invoke(driver.event(verb.id, args, settlement, {
                instance,
                planHash,
                evidence: encodeSignedGestureEvidence(proof),
              })),
            );
          });
        }
        panel.append(item);
      }
    };
    const apply = (rows: ReturnType<typeof decodeRows>) => {
      if (rows.instance !== instance || rows.view !== view.id || rows.hasMore) {
        return unavailable();
      }
      for (const edit of rows.edits) {
        if (edit.kind === "remove") panel.replaceChildren();
        if (edit.kind === "update") render(edit.fields.get(column)?.value);
      }
    };
    const first = await driver.subscribe(subscription, undefined, options);
    if (first.kind !== "first") return unavailable();
    apply(decodeRows(first, subscription, api));
    const release = driver.onFrame((frame) => {
      if (!frame.deltas.some((d) => d.subId === subscription)) return;
      try {
        apply(decodeRows(frame, subscription, api));
      } catch {
        unavailable();
      }
    });
    connection.socket.addEventListener("close", release, { once: true });
  } catch {
    unavailable();
  }
}
