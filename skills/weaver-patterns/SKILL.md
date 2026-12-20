---
name: weaver-patterns
description: Help someone make a compiled pattern for their own Weaver deployment.
---

# Patterns for Weaver

Talk about what the person wants to do, save or share. Keep their source and
lineage lock together. Check the target deployment, supported client and signer
before promising installation. A running local preview does not prove the user's
Weaver can load it.

Start with `skills/pattern-dev/SKILL.md`. Build and test in the person's working
directory. Reuse an existing instance only after matching its address and
lineage. Preview updates with `cf check`. Ask before installing on their
deployment and follow `docs/development/cf.md` for saving and connecting. Verify
the rendered result in Weaver, including a reload and any invited viewer. Say
explicitly when only the local preview was tested.
