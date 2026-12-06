# Only the claude Kit gets Anthropic credentials

Every other Kit uses OpenRouter with the `openrouter/free` model router and has no Anthropic endpoint on its Allowlist, so a mis-configured or compromised Agent cannot spend the Anthropic account. A unit test over all Kits enforces this. We rejected a shared "any provider" default because the Anthropic token is the expensive one. Consequence: tools that would otherwise default to Claude (paseo, paperclip) run opencode on OpenRouter instead, and no `claude` binary is installed in those Kits.
