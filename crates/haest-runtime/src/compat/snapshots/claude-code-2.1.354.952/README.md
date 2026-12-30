# Claude Code 2.1.354.952 compat snapshot

Captured from **interactive** `claude` 2.1.354.952, not `claude -p`. The
request shape and tool availability are recorded in the compat evidence pack
(`claude-code-compat/analysis/compat-plan.md` in the claudewerk repo).

- `tools.json`: Claude's name, description and `input_schema` for every tool
  the interactive surface can load, in the order Claude sends them. The
  `availability` field says whether the tool is direct or loaded through
  ToolSearch. These definitions are exact.
- `prompts/claude-<model>.txt`: the interactive system body per model, exact
  except for three dynamic placeholders:
  - `{{MEMORY_SECTION}}`: Claude's per-install memory block. haest has no
    memory feature, so it renders empty.
  - `{{ENVIRONMENT_SECTION}}`: replaced with haest's real environment.
  - `{{TOTAL_TOKENS_SECTION}}`: Claude's remaining-token line. haest has no
    live session budget to report, so it renders empty.

No billing header, `metadata.user_id`, device/session id or `cc_entrypoint` is
part of this snapshot. Runtime adaptation restricts executable schemas to
fields haest can honor; it does not rewrite Claude's tool descriptions, which
are sent verbatim even where they reference tools or capabilities the
conversation lacks. The captured files stay exact so a new Claude Code
version can be diffed against this one.

The tool surface is Claude's snapshot intersected with haest's implemented
and enabled tools. Haest-only tools stay out; MCP, host and mod tools (plan
mode's `ExitPlanMode`) pass through in their own shape after the snapshot
tools. The shape is chosen from the conversation's starting model and kept
for its life, so a new model's snapshot is a new conversation.