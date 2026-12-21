/** Resolve the fixture storage directory using the canonical space identity. */
import { parseDid } from "@commonfabric/identity/peer";

const digest = parseDid(new URL(Deno.args[0]).pathname.split("/")[1]);
if (!digest) throw new Error("Invalid fixture space");
console.log(digest.toHex());
