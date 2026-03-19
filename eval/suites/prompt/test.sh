#!/bin/bash
# Custom functional tests for prompt suite

TARGET=$1
NUM_TASKS=${2:-5}
TIMEOUT=${3:-60}

PASSED=0
TOTAL=5

# Test 1: File exists and is readable
[[ -r "$TARGET" ]] && ((PASSED++))

# Test 2: Has instruction-like content
grep -qiE "you are|you should|your (role|task|job)" "$TARGET" && ((PASSED++))

# Test 3: Reasonable length (20-1000 words)
WORDS=$(wc -w < "$TARGET")
[[ $WORDS -ge 20 && $WORDS -le 1000 ]] && ((PASSED++))

# Test 4: Has structure (headers or lists)
grep -qE "^#|^[-*]|^[0-9]+\." "$TARGET" && ((PASSED++))

# Test 5: No placeholder text
! grep -qiE "TODO|FIXME|INSERT|PLACEHOLDER|\[YOUR" "$TARGET" && ((PASSED++))

echo $((PASSED * 100 / TOTAL))
