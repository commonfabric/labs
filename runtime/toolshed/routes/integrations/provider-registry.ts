/**
 * OAuth2 Provider Registry
 *
 * Auto-wires OAuth2 provider routes from ProviderDescriptor objects,
 * replacing per-provider boilerplate (handlers.ts, routes.ts, index.ts).
 *
 * To add a new OAuth2 provider, create a descriptor in its own directory
 * (see airtable.descriptor.ts or google.descriptor.ts for examples) and
 * add it to the DESCRIPTORS array below.
 */

import { AirtableDescriptor } from "./airtable-oauth/airtable.descriptor.ts";
import { DiscordDescriptor } from "./discord-oauth/discord.descriptor.ts";
import { GitHubDescriptor } from "./github-oauth/github.descriptor.ts";
import { GoogleDescriptor } from "./google-oauth/google.descriptor.ts";
import { LinearDescriptor } from "./linear-oauth/linear.descriptor.ts";
import { NotionDescriptor } from "./notion-oauth/notion.descriptor.ts";
import type { ProviderDescriptor } from "./oauth2-common/oauth2-common.types.ts";
import { oauthStateKey } from "./oauth2-common/oauth2-state.ts";
import { createProviderRouters } from "./provider-routers.ts";
import { SpotifyDescriptor } from "./spotify-oauth/spotify.descriptor.ts";
import { StravaDescriptor } from "./strava-oauth/strava.descriptor.ts";
import { deploymentSpaceAuthority } from "@/lib/deployment-space-authority.ts";
import { identity } from "@/lib/identity.ts";

//
// Descriptor catalog — add new OAuth2 providers here
//

export const DESCRIPTORS: ProviderDescriptor[] = [
  GoogleDescriptor,
  AirtableDescriptor,
  GitHubDescriptor,
  NotionDescriptor,
  LinearDescriptor,
  SpotifyDescriptor,
  DiscordDescriptor,
  StravaDescriptor,
];

/**
 * Build routers for every registered OAuth2 provider, wired to the server's
 * runtime, identity, and space ACLs.
 */
export async function buildProviderRouters() {
  return createProviderRouters(DESCRIPTORS, {
    // Read at request time: this module is evaluated inside the import cycle
    // through `@/index.ts` that the authority's module is part of.
    authority: () => deploymentSpaceAuthority(),
    stateKey: await oauthStateKey(identity),
  });
}
