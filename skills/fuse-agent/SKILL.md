---
name: fuse-agent
description: Use a mounted row projection from an agent workflow.
user-invocable: false
---

# Working through the mount

Use `skills/fuse-workflow/SKILL.md` to identify the deployment, mount and
principal. Check the selected space and delegation before acting. The files are
projections. Consult `runtime/fuse/row-mount/` for the write operations the
mount can submit and their outcome handling.

For source updates use `skills/pattern-deploy/SKILL.md`. Verify the result
through the same viewer's subscription. A stale directory listing alone does not
establish whether a submitted change committed.
