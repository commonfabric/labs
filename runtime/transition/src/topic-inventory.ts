/** Pins Topic result schemas that own durable arguments and comment lists. */

import type { Declaration } from "./source.ts";

/** Module digests and canonical result schema hashes for UI results. */
export const topicViews: Declaration[] = [
  [
    "SISv4ZO87DQGl1RQRKhWIlGnlmErbiMg1Edf4Aib810",
    "fid1:7nQS62niQR82GCsiwyiACOEWWIxSR0HcZcL8MUxqmkE",
  ],
  [
    "KpRwaUCitH37wbcxsBF-J70m9rzJzO6s0g54p6USeeU",
    "fid1:v2FhFEtXzeBVYkboCYCAFr4oxpgl0T_JMp6rt4v3mAo",
  ],
  [
    "Hdi0ptIRva7gMe3Rycaq_NSQeerjl5WopFveE5NtGgE",
    "fid1:PWIhFB61SLM21p_mje92mhEOwnYv0hoS5ziYbfvtcMk",
  ],
  [
    "tqVgIidKF7sb17mZr1COtvaviFLAUPCQjcRd17YOC1Y",
    "fid1:v2FhFEtXzeBVYkboCYCAFr4oxpgl0T_JMp6rt4v3mAo",
  ],
  [
    "CGnFYIa2-TCOPGdflVLfXCLy7D7FISanVS-w9rFNZLI",
    "fid1:UrsUCECnVQJG5nbK16IIhegqLmbSsBkKjgYE5n6UL_U",
  ],
].map(([pattern, schemaHash]) => ({
  pattern,
  schemaHash,
  kind: "topic-view",
  state: "view",
}));
