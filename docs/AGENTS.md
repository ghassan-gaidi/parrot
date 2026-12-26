# Coding agent integration

Coding agents (Claude Code, Codex, Cursor, and others) write tests that pass
without proving anything. Put Parrot in the agent's loop so it checks its own
work before it commits or claims a test is done.

## One command

```sh
parrot install-agent              # Claude Code + Codex + Cursor
parrot install-agent --tool claude
parrot install-agent --tool cursor
parrot install-agent --tool codex
```

The command writes:

| File | Purpose |
|---|---|
| `.parrot/agent/SKILL.md` | Canonical instructions, readable by any agent. |
| `.claude/skills/parrot/SKILL.md` | Claude Code skill. |
| `.claude/hooks/parrot-stop.sh` | Claude Code `Stop` hook: exits `2` with the static findings when `parrot check --static-only` reports anything. |
| `.claude/settings.json` | Merges the Stop hook entry; other keys are kept and a second run does not duplicate the hook. |
| `.cursor/rules/parrot.mdc` | Always-applied Cursor rule. |
| `.codex/parrot.md` | Codex instructions; include it from `AGENTS.md` (for example `@.codex/parrot.md`). |

Add `.parrot/` to `.gitignore`, and commit the agent files you want the team
to share. `install-agent` is idempotent and does not overwrite unrelated
settings.

## What the agent is told

- Before a commit: run `parrot check --static-only` and fix every finding
  (`PAR001`-`PAR011`). Do not silence findings with `parrot-ignore`, baselines,
  or lowered rule severity.
- Before claiming a test is complete: run `parrot diff main..HEAD` (or
  `parrot`). Kill every surviving mutant with a focused assertion; explain
  equivalent mutants in the final message.
- Never make checks pass by deleting or weakening tests, adding skip/focus
  directives, catching assertion failures, mocking the code under test, or
  writing tautological assertions.
- If the baseline fails, fix the suite first: Parrot exits `3` and skips
  mutation.

## Manual setup

Claude Code (`~/.claude/settings.json` or `.claude/settings.json`):

```json
{
  "hooks": {
    "Stop": [
      {
        "matcher": "",
        "hooks": [{ "type": "command", "command": ".claude/hooks/parrot-stop.sh" }]
      }
    ]
  }
}
```

Any agent that reads `AGENTS.md`: add a short block such as

```md
## Before committing or claiming a test passes

Run `parrot check --static-only` before a commit and `parrot` before claiming a
test proves anything. Fix every finding and every surviving mutant with real
assertions. Do not suppress findings or weaken tests to make the checks pass.
```

## CI backstop

The Stop hook only runs locally. Add the GitHub Action with `comment: true`
(see [CLI.md](CLI.md#github-actions-composite-action)) so the same audit is
posted to the pull request even when an agent skips the hook.
