/**
 * The router for push deliveries into ingest channels. Mounted on every
 * deployment, and answering 404 to every request on one where Gmail push is
 * not configured.
 */

import { deploymentSpaceAuthority } from "@/lib/deployment-space-authority.ts";
import { ingestServiceSpace } from "@/routes/ingest/service-space.ts";
import { createIngestPushRouter } from "./ingest-push.handlers.ts";
import {
  gmailPushAudience,
  gmailPushEnabled,
  gmailPushServiceAccounts,
  googleSigningKeys,
} from "./gmail-push.config.ts";

export default createIngestPushRouter({
  // Looked up on each request: the server's entry point, which that module
  // imports, loads this module while that one is still loading.
  authority: () => deploymentSpaceAuthority(),
  serviceSpace: ingestServiceSpace,
  keys: googleSigningKeys,
  audience: gmailPushAudience,
  serviceAccounts: gmailPushServiceAccounts,
  enabled: gmailPushEnabled,
});
