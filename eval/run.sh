#!/bin/bash
set -euo pipefail

# SIA Evaluation Framework - Universal Entry Point
# Works with CLI, OpenClaw Skill, and PLYGLT

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
source "$SCRIPT_DIR/lib/harness.sh"
source "$SCRIPT_DIR/lib/scoring.sh"
source "$SCRIPT_DIR/lib/providers.sh"

# Defaults
SUITE="prompt"
TARGET=""
JUDGE_PROVIDER="ollama"
JUDGE_MODEL="qwen3:8B"
NUM_TASKS=5
OUTPUT_FORMAT="human"  # human | json | sia
BASELINE_FILE=""
RUBRICS="helpfulness,accuracy,conciseness"
TIMEOUT=60

# Parse arguments
while [[ $# -gt 0 ]]; do
  case $1 in
    --suite) SUITE="$2"; shift 2 ;;
    --target) TARGET="$2"; shift 2 ;;
    --judge) JUDGE_PROVIDER="$2"; shift 2 ;;
    --model) JUDGE_MODEL="$2"; shift 2 ;;
    --tasks) NUM_TASKS="$2"; shift 2 ;;
    --format) OUTPUT_FORMAT="$2"; shift 2 ;;
    --baseline) BASELINE_FILE="$2"; shift 2 ;;
    --rubrics) RUBRICS="$2"; shift 2 ;;
    --timeout) TIMEOUT="$2"; shift 2 ;;
    --help) show_help; exit 0 ;;
    *) echo "Unknown option: $1"; exit 1 ;;
  esac
done

if [[ -z "$TARGET" ]]; then
  echo "Error: --target is required" >&2
  exit 1
fi

# Load suite
SUITE_DIR="$SCRIPT_DIR/suites/$SUITE"
if [[ ! -d "$SUITE_DIR" ]]; then
  echo "Error: Suite '$SUITE' not found at $SUITE_DIR" >&2
  exit 1
fi

# Run evaluation
log "Starting evaluation: suite=$SUITE target=$TARGET"
log "Judge: $JUDGE_PROVIDER/$JUDGE_MODEL"
log "Tasks: $NUM_TASKS, Timeout: ${TIMEOUT}s"

# 1. Functional tests (40%)
FUNCTIONAL_SCORE=$(run_functional_tests "$SUITE_DIR" "$TARGET" "$NUM_TASKS" "$TIMEOUT")
log "Functional score: $FUNCTIONAL_SCORE/100"

# 2. Quality assessment via LLM judge (35%)
QUALITY_SCORE=$(run_quality_assessment "$SUITE_DIR" "$TARGET" "$JUDGE_PROVIDER" "$JUDGE_MODEL" "$RUBRICS")
log "Quality score: $QUALITY_SCORE/100"

# 3. Efficiency metrics (15%)
EFFICIENCY_SCORE=$(calculate_efficiency "$TARGET" "$SUITE")
log "Efficiency score: $EFFICIENCY_SCORE/100"

# 4. Regression check if baseline provided (10%)
if [[ -n "$BASELINE_FILE" ]]; then
  REGRESSION_SCORE=$(check_regression "$TARGET" "$BASELINE_FILE" "$SUITE_DIR")
else
  REGRESSION_SCORE=100  # No regression possible without baseline
fi
log "Regression score: $REGRESSION_SCORE/100"

# Composite score
COMPOSITE=$(echo "scale=2; ($FUNCTIONAL_SCORE * 0.40) + ($QUALITY_SCORE * 0.35) + ($EFFICIENCY_SCORE * 0.15) + ($REGRESSION_SCORE * 0.10)" | bc)

# Output based on format
case $OUTPUT_FORMAT in
  human)
    echo ""
    echo "=== Evaluation Results ==="
    echo "Suite: $SUITE"
    echo "Target: $TARGET"
    echo ""
    echo "Functional Tests: $FUNCTIONAL_SCORE/100 (40%)"
    echo "Quality Score:    $QUALITY_SCORE/100 (35%)"
    echo "Efficiency:       $EFFICIENCY_SCORE/100 (15%)"
    echo "Regression:       $REGRESSION_SCORE/100 (10%)"
    echo ""
    echo "composite_score: $COMPOSITE"
    ;;
  json)
    cat <<ENDJSON
{
  "suite": "$SUITE",
  "target": "$TARGET",
  "scores": {
    "functional": $FUNCTIONAL_SCORE,
    "quality": $QUALITY_SCORE,
    "efficiency": $EFFICIENCY_SCORE,
    "regression": $REGRESSION_SCORE,
    "composite": $COMPOSITE
  },
  "weights": {
    "functional": 0.40,
    "quality": 0.35,
    "efficiency": 0.15,
    "regression": 0.10
  }
}
ENDJSON
    ;;
  sia)
    # Minimal output for SIA metric extraction
    echo "composite_score: $COMPOSITE"
    ;;
esac
