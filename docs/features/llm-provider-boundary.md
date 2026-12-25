# The language-model provider boundary

For a pattern, follow an effect from the verified plan to the server's
[service](../development/cf.md#configure-services) with the name that the
effect states, `model` by default. Its entry selects the address, the credential
file and the allowed models. When diagnosing a refusal, check that the entry
exists, that it allows the model, that the person who asks may read the prompt,
and that everybody may read it if the `recipient` of the service is `everyone`.
Keep provider credentials outside the served asset tree.

For an agent run, start with the [Rust model gateway](../../runtime/core/harness/model/README.md).
[Gateway request provenance](gateway-request-provenance.md) describes which
attribution fields the gateway receives. Check the
[harness policy](../specs/agent-harness/04-cfc-spec-correspondence.md)
when changing what can reach the model.
