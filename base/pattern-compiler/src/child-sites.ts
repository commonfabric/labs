/** Permanent identities for keyed child applications in the authored template. */

import {
  type FieldLock,
  FieldLockError,
  newId,
  parseFieldLock,
  sha256,
} from "./field-lock.ts";
import type { TemplateNode } from "./template.ts";

type Child = Extract<TemplateNode, { child: object }>["child"];

export type ChildPath = [collection: string, module: string, component: string];

export interface ChildSite {
  id: string;
  path: ChildPath;
  site: string;
  retired?: true;
  previousPaths?: ChildPath[];
}

type Application = Pick<Child, "site" | "verb" | "additionalVerbs"> & {
  path: ChildPath;
};

function fail(message: string): never {
  throw new FieldLockError(message);
}

function key(path: ChildPath): string {
  return JSON.stringify(path);
}

function eachChild(
  value: TemplateNode | TemplateNode[] | undefined,
  visit: (child: Child) => void,
): void {
  if (Array.isArray(value)) {
    for (const element of value) eachChild(element, visit);
  } else if (value && typeof value === "object") {
    if ("child" in value) visit(value.child);
    else if ("children" in value) eachChild(value.children, visit);
    else if ("item" in value) eachChild(value.item, visit);
    else if ("yes" in value) {
      eachChild(value.yes, visit);
      eachChild(value.no, visit);
    }
  }
}

export function bindChildSites(
  source: TemplateNode[] | undefined,
  lock: FieldLock | undefined,
  draft: boolean,
): { template: TemplateNode[] | undefined; applications: Application[] } {
  const template = structuredClone(source);
  const applications: Application[] = [];
  const active = new Map(
    (lock?.childSites ?? []).filter(({ retired }) => !retired)
      .map((entry) => [key(entry.path), entry]),
  );
  const paths = new Set<string>();
  const sites = new Set<string>();
  eachChild(template, (child) => {
    const path = child.path!;
    const pathKey = key(path);
    if (paths.has(pathKey)) fail(`Ambiguous child application at ${pathKey}`);
    paths.add(pathKey);
    applications.push({
      site: child.site,
      verb: child.verb,
      ...(child.additionalVerbs
        ? { additionalVerbs: child.additionalVerbs }
        : {}),
      path,
    });
    if (child.additionalVerbs && !draft && !lock) {
      fail("A multi-verb child requires a locked application site");
    }
    if (lock && !draft) {
      const locked = active.get(pathKey);
      if (!locked) {
        fail(`A child application has no locked identity: ${pathKey}`);
      }
      child.site = locked.site;
      child.siteId = locked.id;
    } else {
      delete child.path;
    }
    if (sites.has(child.site)) {
      fail(`Ambiguous child application name ${child.site}`);
    }
    sites.add(child.site);
  });
  if (
    lock && !draft &&
    (active.size !== paths.size ||
      [...active.keys()].some((path) => !paths.has(path)))
  ) {
    fail("An active child identity has no authored application");
  }
  return { template, applications };
}

export async function evolveChildSites(
  applications: Application[],
  previous: FieldLock,
  adopt: boolean,
): Promise<FieldLock> {
  const lock = parseFieldLock(previous);
  if (adopt && lock.childSites !== undefined) {
    fail("Child applications are already locked");
  }
  const sites = lock.childSites ?? [];
  const paths = new Set(applications.map((app) => key(app.path)));
  let changed = false;
  for (const entry of sites) {
    if (!entry.retired && !paths.has(key(entry.path))) {
      entry.retired = true;
      changed = true;
    }
  }
  for (const app of applications) {
    const pathKey = key(app.path);
    if (sites.some(({ retired, path }) => !retired && key(path) === pathKey)) {
      continue;
    }
    const generations = sites.filter(({ path, previousPaths }) =>
      [path, ...(previousPaths ?? [])].some((candidate) =>
        key(candidate) === pathKey
      )
    ).length;
    if (adopt && app.additionalVerbs) {
      fail("A multi-verb child has no legacy application identity to adopt");
    }
    const id = adopt
      ? await sha256(`cf-fixture-child-binding/v1\0${app.site}\0${app.verb}`)
      : await newId(lock.lineage, ["child", ...app.path], generations + 1);
    sites.push({ id, path: app.path, site: app.site });
    changed = true;
  }
  return changed
    ? parseFieldLock({
      ...lock,
      childSites: sites,
      revision: lock.revision + 1,
    })
    : lock;
}

export function renameChildSite(
  previous: FieldLock,
  from: ChildPath,
  to: ChildPath,
): FieldLock {
  const lock = parseFieldLock(previous);
  const entries = lock.childSites ?? [];
  const entry = entries.find(({ retired, path }) =>
    !retired && key(path) === key(from)
  );
  if (
    !entry ||
    entries.some(({ retired, path }) => !retired && key(path) === key(to))
  ) {
    fail("Rename one active child application to an unused path");
  }
  entry.previousPaths = [...(entry.previousPaths ?? []), entry.path];
  entry.path = to;
  lock.revision++;
  return parseFieldLock(lock);
}
