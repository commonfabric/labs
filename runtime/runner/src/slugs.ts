import { validateSlug } from "@commonfabric/addresses/slugs";
import type { MemorySpace } from "@commonfabric/memory/interface";
import { hashOf } from "@commonfabric/data-model";

/**
 * What a slug's id is derived from: the space that holds the slug, and the
 * slug.
 *
 * This is a type alias, not an `interface`, because `slugIdForSpace()` hashes
 * one, and what gets hashed is a `FabricValue`. An `interface` is never
 * assignable to `FabricPlainObject`, however plain its members: TypeScript
 * gives an anonymous object type the implicit index signature which that
 * requires, and does not give one to an interface.
 */
export type SlugCause = {
  space: MemorySpace;
  slug: string;
};

export {
  isSlugAddress,
  isValidSlug,
  validateSlug,
} from "@commonfabric/addresses/slugs";

export function slugCause(space: MemorySpace, slug: string): SlugCause {
  return { space, slug: validateSlug(slug) };
}

export function slugIdForSpace(space: MemorySpace, slug: string): string {
  return hashOf({ causal: slugCause(space, slug) }).taggedHashString;
}

/**
 * The one cell in a space that names its slugs: a map keyed by slug name,
 * `true` at every key. It exists because slug cells are unenumerable by
 * construction — each lives at an id derived from its name, so nothing can
 * find a name it was never told — and "arrive by name" needs names a caller
 * can discover.
 *
 * The index holds names and nothing else. The slug cell stays the one
 * authority on where a name points; a copy of the target here would be a
 * second answer that could disagree with it.
 *
 * The cause is shaped unlike any slug's — `{space, slugIndex: true}` against
 * `{space, slug}` — so the index can never collide with a slug cell however
 * a name is chosen.
 */
export function slugIndexIdForSpace(space: MemorySpace): string {
  return hashOf({ causal: { space, slugIndex: true } }).taggedHashString;
}
