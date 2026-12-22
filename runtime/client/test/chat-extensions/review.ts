/// <reference path="./page.ts" />

/** Exercises the trusted shell in isolation with a fixture disclosure for R4. */

import { expect } from "@std/expect";

import type { Page } from "playwright-core";

import { sha256 } from "@commonfabric/content-hash";

import { parseDid, verifySignature } from "../../src/identity/mod.ts";
import { coseToBeSigned } from "@commonfabric/identity/cose";
import { ReviewBook } from "../../src/trusted/mod.ts";

/** Checks the approved bytes, native cancel and substitution of either value. */
export async function reviewControl(page: Page, did: string, plan: string) {
  const book = new ReviewBook({
    session: did,
    principal_key: Array.from(parseDid(did)!),
    claim_class: 0,
  });
  const bindings = { reaction: "Offer help", destination: "Garden" };
  const encoder = new TextEncoder();
  for (const action of ["cancel", "reaction", "destination", "confirm"]) {
    const review = book.issue({
      plan_hash: plan,
      template_hash: "fixture",
      instance: "fixture-Lunch",
      owning_row: "fixture-offer",
      action_node: "ⓘ Adopt",
      positions: { space: 1 },
      disclosed_bindings: bindings,
      inputs: [],
    }, 60000);
    const response = page.evaluate(
      (review) => document.chatProbe.confirm(review),
      review,
    );
    const dialog = page.locator("body > dialog:modal");
    expect(await dialog.locator("h2").innerText()).toBe("ⓘ Adopt");
    const pre = dialog.locator("pre");
    expect(await pre.innerText()).toBe(JSON.stringify(bindings, null, 2));
    if (action === "cancel" || action === "confirm") {
      await dialog.getByRole("button", {
        name: action === "cancel" ? "Cancel" : "Confirm",
        exact: true,
      }).click();
    } else {
      await pre.evaluate((node, key) => {
        const data = JSON.parse(node.textContent!);
        data[key] = key === "reaction" ? "Co-sign" : "Lunch";
        node.textContent = JSON.stringify(data, null, 2);
      }, action);
    }
    const result = await response;
    expect(await dialog.count()).toBe(0);
    if (action !== "confirm") {
      expect(result).toBeNull();
      continue;
    }
    if (!result) throw new Error("Missing confirmation");
    expect(
      verifySignature(
        result.key,
        coseToBeSigned(encoder.encode("cf-gesture\n" + result.payload)),
        result.signature,
      ),
    ).toBe(did);
    const payload = JSON.parse(result.payload);
    expect(payload.nonce).toBe(review.nonce);
    expect(payload.plan_hash).toBe(plan);
    expect(payload.owning_row).toBe(review.owning_row);
    expect(payload.disclosed_digest).toBe(
      sha256(
        encoder.encode(
          JSON.stringify([["destination", "Garden"], [
            "reaction",
            "Offer help",
          ]]),
        ),
      ).toHex(),
    );
  }
}
