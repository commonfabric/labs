/** A segment in the tree of paths touched by a document's revisions. */
type PathNode = {
  children?: Map<string, PathNode>;
  /** Newest patch leaf at this path. */
  at: number;
  /** Newest patch leaf at or below this path. */
  below: number;
  /** Newest patch reporting a change to this path's direct key set. */
  keys: number;
};

/** Revision sequences are nonnegative, so -1 precedes every write. */
const emptyNode = (): PathNode => ({ at: -1, below: -1, keys: -1 });

/** Indexes recursive and shape-only conflicts in one tree of patch leaves. */
export class TouchedPathIndex {
  readonly #root = emptyNode();

  /** Records a leaf and, for a structural write, its parent's key-set change. */
  add(path: readonly string[], seq: number, changesParentKeys: boolean): void {
    let node = this.#root;
    let parent = node;
    node.below = Math.max(node.below, seq);
    for (const segment of path) {
      parent = node;
      const children = node.children ??= new Map<string, PathNode>();
      let child = children.get(segment);
      if (child === undefined) {
        child = emptyNode();
        children.set(segment, child);
      }
      node = child;
      node.below = Math.max(node.below, seq);
    }
    node.at = Math.max(node.at, seq);
    if (changesParentKeys) parent.keys = Math.max(parent.keys, seq);
  }

  /** Returns the newest matching revision, or undefined for an untouched read. */
  newestMatching(
    path: readonly string[],
    shallow: boolean,
  ): number | undefined {
    let node = this.#root;
    let newest = shallow ? Math.max(node.at, node.keys) : node.at;
    for (const segment of path) {
      const child = node.children?.get(segment);
      if (child === undefined) return newest < 0 ? undefined : newest;
      node = child;
      newest = Math.max(newest, node.at);
      if (shallow) newest = Math.max(newest, node.keys);
    }
    if (!shallow) newest = Math.max(newest, node.below);
    return newest < 0 ? undefined : newest;
  }
}
