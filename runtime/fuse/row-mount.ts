import { rowEndpoint, RowSession, rowWorkloadSlug } from "./row-protocol.ts";
import type { FsTree } from "./tree.ts";

export async function compiledRowMounts(apiUrl: string, spaces: string[]) {
  const targets = spaces.length ? spaces : ["default"];
  const endpoints = await Promise.all(
    targets.map(async (space) => ({
      space,
      endpoint: await rowEndpoint(apiUrl, space),
    })),
  );
  const matched = endpoints.filter(
    (edge): edge is { space: string; endpoint: URL } => !!edge.endpoint,
  );
  if (matched.length && matched.length !== endpoints.length) {
    throw new Error(
      "Mount all compiled-row spaces from a single server or mount them separately",
    );
  }
  return matched;
}

/** Exposes one authenticated, mount-time view file per compiled-row workload. */
export async function fillCompiledRowMount(
  tree: FsTree,
  targets: { space: string; endpoint: URL }[],
  sessionPath?: string,
) {
  if (sessionPath && targets.length !== 1) {
    throw new Error(
      "A compiled-row session file is scoped to one mounted space",
    );
  }
  for (const { space, endpoint } of targets) {
    const session = await RowSession.open(endpoint, sessionPath);
    const catalog = await session.request("api/catalog");
    const dir = tree.addDir(tree.rootIno, space);
    for (const item of catalog.patterns) {
      if (!/^[A-Za-z0-9_-]+$/.test(item.id)) {
        throw new Error("Invalid compiled-row catalog workload ID");
      }
      const pattern = tree.addDir(dir, rowWorkloadSlug(item.id));
      const view = await session.view(item.id);
      tree.addFile(
        pattern,
        "view.json",
        JSON.stringify(view, null, 2) + "\n",
        "object",
      );
    }
  }
}
