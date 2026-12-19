# The language-model provider boundary

For a pattern, follow an effect from the verified plan to the server's
[connector binding](../development/cf.md#bind-a-space-to-a-connector).
The binding selects the destination and the credential file. Check the
space, plan hash, effect, site, grant and allowed models when diagnosing
a refusal. Keep provider credentials outside the served asset tree.

For an agent run, start with the [Rust model gateway](../../runtime/core/harness/model/README.md).
[Gateway request provenance](gateway-request-provenance.md) describes which
attribution fields the gateway receives. Check the
[harness policy](../specs/agent-harness/04-cfc-spec-correspondence.md)
when changing what can reach the model.
