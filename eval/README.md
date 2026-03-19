# SIA Evaluation Framework

A portable evaluation framework that works across all SIA deployment targets:
- **CLI**: `sia run --evaluate "./eval/run.sh"`
- **OpenClaw Skill**: Integrated via skill config
- **PLYGLT**: Kernel-level evaluation with sandbox isolation

## Philosophy

Proxy metrics (line count, token count) are easy to game. Real evaluation requires:

1. **Behavioral tests** — Does the artifact actually work correctly?
2. **Quality rubrics** — Is the output good by human standards?
3. **Regression checks** — Did we break anything that worked before?
4. **Held-out validation** — Test on examples not seen during optimization

## Directory Structure

```
eval/
├── README.md
├── run.sh                 # Universal entry point
├── lib/
│   ├── harness.sh        # Test harness utilities
│   ├── scoring.sh        # Scoring functions
│   └── providers.sh      # LLM provider abstractions
├── suites/
│   ├── prompt/           # Prompt optimization tests
│   ├── code/             # Code quality tests
│   ├── config/           # Config optimization tests
│   └── custom/           # User-defined test suites
├── rubrics/
│   ├── helpfulness.md    # Scoring rubric for helpfulness
│   ├── accuracy.md       # Scoring rubric for accuracy
│   └── conciseness.md    # Scoring rubric for conciseness
└── results/              # Test results (gitignored)
```

## Usage

### CLI
```bash
sia run \
  --target prompt.md \
  --evaluate "./eval/run.sh --suite prompt --target prompt.md" \
  --metric "composite_score: ([\d.]+)" \
  --direction maximize
```

### OpenClaw Skill
```yaml
# In skill config
evaluate:
  suite: prompt
  rubrics: [helpfulness, accuracy, conciseness]
  tasks: 10
  judge: ollama/qwen3:8B
```

### PLYGLT
```json
{
  "evaluate": {
    "suite": "prompt",
    "sandbox": true,
    "trust_tier_override": "T2",
    "timeout_seconds": 300
  }
}
```

## Scoring Model

```
COMPOSITE_SCORE = (
  FUNCTIONAL_TESTS × 0.40 +    # Does it work?
  QUALITY_SCORE × 0.35 +       # Is it good?
  EFFICIENCY_SCORE × 0.15 +    # Is it concise?
  REGRESSION_SCORE × 0.10      # Did we break anything?
)
```

## Adding Custom Suites

1. Create `eval/suites/mytest/`
2. Add `tasks.json` with test cases
3. Add `score.sh` with scoring logic
4. Reference via `--suite mytest`
