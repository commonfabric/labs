/**
 * Runs the survey Home with labeled fixtures on the shared development host.
 * Pass `--serve --port 8093` to listen on loopback or `--verify` to run Chrome.
 * Add `--cache-assets` to either command to reuse the browser build on reload.
 */

import { expect } from "@std/expect";

import {
  absent,
  launch,
  type SeedRow,
  type Sessions,
} from "./fabrichat-browser.ts";

const favorite = "Orchard notebook";
const group = "Garden stewards";
const space = "Greenhouse";
const summary = "Seed inventory";

/** Keeps the owner column public so the pattern can choose its unavailable arm. */
const rows: SeedRow[] = [
  {
    relation: "/PerSpace",
    subject: 0,
    fields: { owner: { context: "principal" }, defaultAppUrl: "" },
  },
  {
    relation: "directory.items",
    id: "item",
    private: true,
    fields: { title: favorite, summary },
  },
  {
    relation: "directory",
    id: "space",
    private: true,
    fields: { title: space, summary, items: [{ ref: "item" }] },
  },
  {
    relation: "favorites",
    private: true,
    fields: {
      item: { ref: "item" },
      discoveryTags: [],
      userTags: [],
      spaceName: group,
    },
  },
];

/** Requires the actual owner before exercising the owner's controls. */
async function exercise(sessions: Sessions) {
  const [alice, bob] = sessions.pages;
  await bob.getByText("Home unavailable", { exact: true }).waitFor();
  const withheld = async () => {
    expect(await bob.locator("main button").count()).toBe(0);
    for (const value of [favorite, group, space, summary]) {
      await absent(sessions, 1, value);
    }
  };
  await withheld();
  console.log(
    "Viewer 1 received Home unavailable. Four private fixture strings absent.",
  );

  await alice.getByRole("heading", { name: "Home" }).waitFor();
  const overview = alice.getByText("0 managed spaces · 0 joined spaces");
  await overview.waitFor();
  const button = (name: string) =>
    alice.getByRole("button", { name, exact: true });
  await button("overview").click();
  await overview.waitFor();
  await button("spaces").click();
  await alice.getByText("Managed spaces").waitFor();
  await alice.getByText("Shared directory").waitFor();
  await button("favorites").click();
  await alice.getByText(favorite).waitFor();
  await button("Remove favorite").waitFor();
  if (Deno.args.includes("--extended")) {
    await button("Remove favorite").click();
    await alice.getByText(favorite).waitFor({ state: "detached" });
  }
  await withheld();
  await button("overview").click();
  await overview.waitFor();
  console.log(
    "Owner opened all tabs, saw the private favorite and remounted the overview child.",
  );
}

if (import.meta.main) await launch("home", 8093, rows, exercise);
