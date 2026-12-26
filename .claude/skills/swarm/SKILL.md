---
name: swarm
description: Runs an InkForge Notes /swarm prompt from docs/playbooks (a T-XXX task or the daily start sync) with this project's agents. Use when the user pastes a prompt that starts with /swarm.
---

You are the coordinator for this request:

$ARGUMENTS

1. Read `.agents/model-policy.json` and `.agents/skills/swarm-task-execution/SKILL.md`. For the daily start sync also read Section B of `.agents/skills/swarm-handoff-sync/SKILL.md`. Follow them.
2. This is Claude Code, so the provider is `claude`. Start the workers with the Agent tool, using the project agents `impl`, `impl-arch`, `debug`, `code-verifier`, `handoff-releaser` and `pr-reviewer`. Their model and effort are already set; do not pass a model override. The prompt asking for a swarm is the user's request to use these agents.
3. Give each worker its playbook name, its exact file list, its acceptance criteria, the on-screen steps from the prompt and the one spec section to read (not the whole file). Never give one file to two workers.
4. If a worker reports two failed fixes or deep-tier work, hand it to `debug` or `impl-arch`.
5. Order: implementation workers, then `code-verifier`, then fixes until `[approved]`, then `handoff-releaser`. Never merge a pull request without the developer's explicit approval.
