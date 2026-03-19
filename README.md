# SIA — Self-Improving Agents

A standalone CLI for running autonomous improvement experiments on any measurable artifact.

Based on [Karpathy's AutoResearch](https://github.com/karpathy/autoresearch) pattern, generalized for any domain.

## Installation

```bash
# From source
cargo install --path .

# Or download binary
curl -L https://github.com/squinkydinks/sia/releases/latest/download/sia-linux-x86_64 -o ~/.local/bin/sia
chmod +x ~/.local/bin/sia
```

## Quick Start

```bash
# Improve a prompt file, measuring test success rate
sia run \
  --target prompt.md \
  --evaluate "python test_prompt.py 2>&1" \
  --metric "success_rate: ([\d.]+)" \
  --direction maximize \
  --max-iterations 20

# Improve code, measuring test pass count
sia run \
  --target src/lib.rs \
  --evaluate "cargo test 2>&1 | tail -1" \
  --metric "(\d+) passed" \
  --direction maximize \
  --timeout 1h

# Dry run (show plan without executing)
sia plan --target config.yaml --goal "reduce memory usage"

# Resume interrupted session
sia resume --session abc123

# View experiment history
sia history --last 10
```

## Core Pattern

```
LOOP until (max_iterations OR timeout OR stop_signal):
  1. Read current state (target files, experiment history)
  2. Generate hypothesis (LLM proposes change)
  3. Checkpoint (git commit)
  4. Apply change to target
  5. Run evaluation (external command → numeric metric)
  6. Compare to baseline:
     - IF improved → keep change, update baseline
     - ELSE → revert to checkpoint
  7. Log result to experiment history
```

## Configuration

```yaml
# sia.yaml
target: src/prompt.md
evaluate: "./measure.sh"
metric: "score: ([\d.]+)"
direction: maximize

limits:
  max_iterations: 50
  timeout_seconds: 3600
  max_tokens_per_iteration: 4096
  max_eval_seconds: 300

llm:
  provider: anthropic  # anthropic | openai | ollama
  model: claude-sonnet-4
  # api_key read from ANTHROPIC_API_KEY env var

goal: "Improve the prompt to get higher task completion rates"
constraints:
  - "Keep the prompt under 2000 tokens"
  - "Maintain the existing structure"
```

## LLM Providers

| Provider | Config | API Key Env |
|----------|--------|-------------|
| Anthropic | `provider: anthropic` | `ANTHROPIC_API_KEY` |
| OpenAI | `provider: openai` | `OPENAI_API_KEY` |
| Ollama | `provider: ollama`, `base_url: http://localhost:11434` | — |

## Integrations

- **OpenClaw**: Install the `self-improve` skill for heartbeat/cron integration
- **PLYGLT**: Native kernel integration with trust tiers, sandbox policies, and audit logging

## Safety

- Every change is checkpointed (git commit or file backup)
- Full rollback always possible (`sia rollback --session <id>`)
- Resource limits enforced (iterations, time, tokens, eval time)
- No network access during evaluation by default

## License

MIT
