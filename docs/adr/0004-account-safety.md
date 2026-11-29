---
status: accepted
---

# Stay inside provider terms, the way T3 Code and pandacode do

People use avcode with their own subscription logins, and providers suspend accounts that reach their models through unofficial routes. avcode therefore launches only the unmodified official CLI of each harness, leaves login to that CLI, never touches credentials, identifies itself honestly as `avcode`, and has no automatic switching between accounts. This rules out several things other tools offer: a built-in sign-in, direct calls to a provider's API with subscription credentials, and account pools.

The wording of each provider's terms, with sources and the date they were read, is in `docs/provider-policies.md`.

## Consequences

Nobody can promise that a provider will not change its terms or block an account. avcode's commitment is to do nothing that the terms name as a breach, and to give its users the same exposure as users of T3 Code and pandacode, not more. Antigravity on a consumer plan remains the weakest point, because Google's FAQ calls wrapping `agy` in third-party applications unsupported.
