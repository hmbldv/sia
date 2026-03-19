#!/bin/bash
# Scoring functions

# Run quality assessment via LLM judge
run_quality_assessment() {
  local suite_dir=$1
  local target=$2
  local provider=$3
  local model=$4
  local rubrics=$5
  
  local content
  content=$(cat "$target")
  
  # Build rubric context
  local rubric_text=""
  IFS=',' read -ra RUBRIC_ARRAY <<< "$rubrics"
  for rubric in "${RUBRIC_ARRAY[@]}"; do
    local rubric_file="$SCRIPT_DIR/rubrics/$rubric.md"
    if [[ -f "$rubric_file" ]]; then
      rubric_text+="$(cat "$rubric_file")"$'\n\n'
    fi
  done
  
  # If no LLM available or provider is "none", use heuristic scoring
  if [[ "$provider" == "none" ]] || ! command -v curl &>/dev/null; then
    calculate_heuristic_quality "$target"
    return
  fi
  
  # Build prompt for LLM judge
  local prompt="You are evaluating the quality of a file. Score it from 0-100.

## Rubrics
$rubric_text

## Content to Evaluate
\`\`\`
$content
\`\`\`

Respond with ONLY a JSON object:
{\"score\": <0-100>, \"reasoning\": \"<brief explanation>\"}
"

  # Call LLM
  local response
  response=$(call_llm "$provider" "$model" "$prompt" 2>/dev/null)
  
  if [[ -n "$response" ]]; then
    # Extract score from JSON response
    local score
    score=$(echo "$response" | jq -r '.score // 50' 2>/dev/null || echo 50)
    echo "$score"
  else
    # Fallback to heuristic
    calculate_heuristic_quality "$target"
  fi
}

# Heuristic quality scoring (no LLM needed)
calculate_heuristic_quality() {
  local target=$1
  local score=50  # Start at middle
  
  local content
  content=$(cat "$target")
  local word_count
  word_count=$(echo "$content" | wc -w)
  
  # Has structure (headers, lists)
  grep -q "^#" "$target" && ((score+=10))
  grep -qE "^[-*]|^[0-9]+\." "$target" && ((score+=10))
  
  # Reasonable length
  [[ $word_count -gt 20 && $word_count -lt 500 ]] && ((score+=10))
  
  # No obvious issues
  ! grep -qi "TODO\|FIXME\|XXX" "$target" && ((score+=5))
  
  # Has key instruction words
  grep -qi "should\|must\|always\|never" "$target" && ((score+=5))
  
  # Proper formatting
  [[ $(grep -c "^$" "$target") -gt 2 ]] && ((score+=5))  # Has paragraphs
  
  # Cap at 100
  [[ $score -gt 100 ]] && score=100
  
  echo "$score"
}

# Calculate efficiency metrics
calculate_efficiency() {
  local target=$1
  local suite=$2
  
  local word_count char_count line_count
  word_count=$(wc -w < "$target")
  char_count=$(wc -c < "$target")
  line_count=$(wc -l < "$target")
  
  local score=50
  
  case "$suite" in
    prompt)
      # Ideal prompt: 50-200 words
      if [[ $word_count -ge 30 && $word_count -le 100 ]]; then
        score=100
      elif [[ $word_count -ge 20 && $word_count -le 200 ]]; then
        score=80
      elif [[ $word_count -ge 10 && $word_count -le 500 ]]; then
        score=60
      else
        score=40
      fi
      ;;
    code)
      # Fewer lines generally better (for same functionality)
      if [[ $line_count -le 50 ]]; then
        score=90
      elif [[ $line_count -le 100 ]]; then
        score=75
      elif [[ $line_count -le 200 ]]; then
        score=60
      else
        score=40
      fi
      ;;
    *)
      # Generic: smaller is better, but not too small
      local target_size=1000  # chars
      local diff=$((char_count - target_size))
      [[ $diff -lt 0 ]] && diff=$((-diff))
      score=$((100 - diff / 50))
      [[ $score -lt 0 ]] && score=0
      [[ $score -gt 100 ]] && score=100
      ;;
  esac
  
  echo "$score"
}

# Check for regressions against baseline
check_regression() {
  local target=$1
  local baseline=$2
  local suite_dir=$3
  
  if [[ ! -f "$baseline" ]]; then
    echo 100  # No baseline, no regression
    return
  fi
  
  # Check if suite has custom regression script
  if [[ -x "$suite_dir/regression.sh" ]]; then
    "$suite_dir/regression.sh" "$target" "$baseline"
    return
  fi
  
  # Default: check that target is not significantly worse
  local baseline_score target_score
  baseline_score=$(calculate_heuristic_quality "$baseline")
  target_score=$(calculate_heuristic_quality "$target")
  
  if [[ $target_score -ge $((baseline_score - 10)) ]]; then
    echo 100  # No significant regression
  elif [[ $target_score -ge $((baseline_score - 20)) ]]; then
    echo 75   # Minor regression
  elif [[ $target_score -ge $((baseline_score - 30)) ]]; then
    echo 50   # Moderate regression
  else
    echo 25   # Significant regression
  fi
}
