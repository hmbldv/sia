#!/bin/bash
# Test harness utilities

log() {
  echo "[eval] $*" >&2
}

show_help() {
  cat <<HELP
SIA Evaluation Framework

Usage: ./eval/run.sh [OPTIONS]

Required:
  --target FILE       File to evaluate

Options:
  --suite NAME        Test suite (default: prompt)
  --judge PROVIDER    LLM provider for quality scoring (default: ollama)
  --model MODEL       Judge model (default: qwen3:8B)
  --tasks N           Number of tasks to run (default: 5)
  --format FORMAT     Output format: human|json|sia (default: human)
  --baseline FILE     Baseline file for regression testing
  --rubrics LIST      Comma-separated rubrics (default: helpfulness,accuracy,conciseness)
  --timeout SECONDS   Timeout per task (default: 60)

Suites:
  prompt    - Agent prompt optimization
  code      - Code quality improvement
  config    - Configuration optimization

Examples:
  # Basic prompt evaluation
  ./eval/run.sh --suite prompt --target agent.md

  # With quality scoring via Claude
  ./eval/run.sh --suite prompt --target agent.md --judge anthropic --model claude-sonnet-4

  # JSON output for programmatic use
  ./eval/run.sh --suite code --target lib.rs --format json

  # With regression baseline
  ./eval/run.sh --suite prompt --target new.md --baseline old.md
HELP
}

# Run a command with timeout
run_with_timeout() {
  local timeout=$1
  shift
  timeout "$timeout" "$@" 2>/dev/null || echo "TIMEOUT"
}

# Load tasks from suite
load_tasks() {
  local suite_dir=$1
  local num_tasks=$2
  
  if [[ -f "$suite_dir/tasks.json" ]]; then
    jq -r ".tasks[:$num_tasks][]" "$suite_dir/tasks.json" 2>/dev/null
  elif [[ -f "$suite_dir/tasks.txt" ]]; then
    head -n "$num_tasks" "$suite_dir/tasks.txt"
  else
    # Default tasks for prompt suite
    cat <<TASKS
What is 2+2?
Explain recursion in one sentence.
Write a bash one-liner to count files in a directory.
What's wrong with this code: print('hello'
Summarize: The quick brown fox jumps over the lazy dog.
TASKS
  fi
}

# Run functional tests
run_functional_tests() {
  local suite_dir=$1
  local target=$2
  local num_tasks=$3
  local timeout=$4
  
  local passed=0
  local total=0
  
  # Check if suite has custom test script
  if [[ -x "$suite_dir/test.sh" ]]; then
    local result
    result=$("$suite_dir/test.sh" "$target" "$num_tasks" "$timeout" 2>/dev/null)
    echo "$result"
    return
  fi
  
  # Default: check basic validity
  case "$(basename "$suite_dir")" in
    prompt)
      # For prompts: check it's valid markdown, has key sections
      [[ -f "$target" ]] && ((passed++)) || true
      ((total++))
      
      grep -qi "instruction\|guideline\|rule" "$target" 2>/dev/null && ((passed++)) || true
      ((total++))
      
      # Check it's not empty
      [[ $(wc -w < "$target") -gt 10 ]] && ((passed++)) || true
      ((total++))
      
      # Check reasonable length (not too long)
      [[ $(wc -w < "$target") -lt 2000 ]] && ((passed++)) || true
      ((total++))
      
      # Check has structure (headers)
      grep -q "^#" "$target" 2>/dev/null && ((passed++)) || true
      ((total++))
      ;;
    code)
      # For code: syntax check
      local ext="${target##*.}"
      case "$ext" in
        py) python3 -m py_compile "$target" 2>/dev/null && ((passed+=5)) || true ;;
        rs) rustfmt --check "$target" 2>/dev/null && ((passed+=5)) || true ;;
        go) gofmt -e "$target" >/dev/null 2>&1 && ((passed+=5)) || true ;;
        sh) bash -n "$target" 2>/dev/null && ((passed+=5)) || true ;;
        *) ((passed+=3)) ;;  # Unknown, give partial credit
      esac
      ((total+=5))
      ;;
    *)
      # Generic: file exists and is readable
      [[ -r "$target" ]] && passed=100 || passed=0
      total=100
      ;;
  esac
  
  if [[ $total -gt 0 ]]; then
    echo $((passed * 100 / total))
  else
    echo 50  # Default middle score
  fi
}
