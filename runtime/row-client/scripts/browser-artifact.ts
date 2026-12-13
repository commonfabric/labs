/** The browser build's data contract with the dynamically loaded compiler. */

type Namespace = { active: Readonly<Record<string, number>> };

/** Only the declarations needed for bootstrap rows and input bindings. */
export interface BrowserLock {
  readonly lineage: string;
  readonly relations: Namespace;
  readonly fields: Readonly<Record<string, Namespace>>;
  readonly exports: Namespace;
}

/** The executable fields used to install a root and its dependencies. */
export interface BrowserArtifact {
  readonly name: string;
  readonly children: ReadonlyMap<string, BrowserArtifact>;
  readonly links: ReadonlyMap<number, string>;
  readonly planHash: Uint8Array;
  readonly planBytes: Uint8Array<ArrayBuffer>;
  readonly lock: BrowserLock;
  readonly plan: {
    header: { lineage: Uint8Array };
    views: ReadonlyMap<number, { template?: number }>;
    inputs: ReadonlyMap<number, unknown>;
    relations: ReadonlyMap<number, {
      scope: { variant: string };
      fields: ReadonlyMap<number, unknown>;
    }>;
  };
}
