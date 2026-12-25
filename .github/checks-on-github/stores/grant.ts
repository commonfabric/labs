/**
 * Gives a person a role in a space, with the client that the browser tests use,
 * because `cf grant` asks a person at a terminal.
 *
 *   grant.ts ORIGIN SITE KEY SPACE SUBJECT ROLE
 */

import {
  grant,
  type ROLES,
} from "../../../tasks/open-previous-deployment/spaces.ts";

const [origin, site, key, space, subject, role] = Deno.args;
if (!role) throw new Error("grant.ts ORIGIN SITE KEY SPACE SUBJECT ROLE");
const { server } = JSON.parse(await Deno.readTextFile(`${site}/server.json`));
const owner = {
  origin,
  deployment: server,
  seed: await Deno.readFile(key),
};
await grant(owner, space, subject, role as keyof typeof ROLES);
