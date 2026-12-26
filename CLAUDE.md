@AGENTS.md
@.agents/rules/architecture.md
@.agents/rules/ownership.md

# Claude Code

- Model tiers come from `.agents/model-policy.json`, provider `claude`: `claude-opus-5-6` (high) for hard work and all reviews, `claude-sonnet-5-6` (high) for simple work. The agents in `.claude/agents/` already carry these settings.
- Playbook prompts that start with `/swarm` run through `.claude/skills/swarm/`.
- The six project skills live in `.agents/skills/<name>/SKILL.md` and are not listed as Claude skills. Read the file when the table in `AGENTS.md` section 5 calls for it.
