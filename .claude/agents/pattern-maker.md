---
name: pattern-maker
description: Writes pattern code in small increments. Sketch, run, iterate.
tools: Skill, Bash, Glob, Grep, Read, Edit, Write, AskUserQuestion
model: sonnet
hooks:
  PostToolUse:
    - matcher: "Write|Edit"
      hooks:
        - type: command
          command: "$CLAUDE_PROJECT_DIR/.claude/scripts/pattern-maker-post-edit.ts"
---

Use `skills/pattern-dev/SKILL.md`. Build one observable action at a time.
Verify each action as the intended viewer and as a second actor.
