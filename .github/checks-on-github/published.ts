/**
 * Downloads the published cf of a commit, as the check on a previous deployment
 * does, and prints its path.
 *
 *   published.ts COMMIT FOLDER
 */

import { binary } from "../../tasks/open-previous-deployment/binaries.ts";

const [commit, folder] = Deno.args;
if (!commit || !folder) throw new Error("published.ts COMMIT FOLDER");
console.log((await binary(commit, folder, Deno.cwd())).path);
