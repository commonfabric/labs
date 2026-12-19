---
name: pattern-user
description: Deploys patterns and debugs installed instances via cf CLI.
tools: Skill, Bash, Glob, Grep, Read, Edit, Write, AskUserQuestion
model: sonnet
hooks:
  PostToolUse:
    - matcher: "Bash"
      hooks:
        - type: command
          command: "$CLAUDE_PROJECT_DIR/.claude/scripts/pattern-user-post-bash.ts"
---

Use `skills/cf/SKILL.md` and `skills/pattern-deploy/SKILL.md`.
Confirm the target deployment, space, signing identity and entry.
Run the authored tests before saving. Check the resulting address
through the signed client and verify the rendered view as the intended
viewer. See `docs/development/debugging/README.md` for refusal diagnosis.
