/**
 * Runs the FUSE daemon over a fake bridge, for `linux-mount.test.ts`, which
 * uses the mount from another process. The mount holds one writable directory,
 * `items`, of two files. Standard output carries a line of JSON for each state
 * the daemon reaches and each value it writes to the cell, among the lines the
 * daemon logs.
 */

import { main, PROCESS_HOST } from "../mod.ts";
import { FakeMountBridge, fakePiece, writePath } from "./fake-bridge.ts";

await main(Deno.args, {
  ...PROCESS_HOST,
  createBridge: (tree, execCli, options) => {
    const bridge = new FakeMountBridge(tree, execCli, options);
    const items = { first: "one", second: "two" };
    const piece = fakePiece({ input: { items }, result: {} });
    const directory = tree.addDir(tree.rootIno, "items", "object");
    bridge.writePaths.set(directory, writePath(piece, ["items"]));
    for (const [name, text] of Object.entries(items)) {
      const ino = tree.addFile(directory, name, text, "string");
      bridge.writePaths.set(ino, writePath(piece, ["items", name]));
    }
    bridge.connectSpace = () => Promise.resolve();
    bridge.writeValue = ({ jsonPath }, value) => {
      console.log(JSON.stringify({ jsonPath, value }));
      return Promise.resolve();
    };
    return bridge;
  },
});
