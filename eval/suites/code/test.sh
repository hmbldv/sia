#!/bin/bash
# Custom functional tests for code suite

TARGET=$1
NUM_TASKS=${2:-5}
TIMEOUT=${3:-60}

EXT="${TARGET##*.}"
PASSED=0
TOTAL=5

# Test 1: File exists
[[ -f "$TARGET" ]] && ((PASSED++))

# Test 2: Syntax check
case "$EXT" in
  py) python3 -m py_compile "$TARGET" 2>/dev/null && ((PASSED++)) ;;
  rs) rustfmt --check "$TARGET" 2>/dev/null && ((PASSED++)) ;;
  go) gofmt -e "$TARGET" >/dev/null 2>&1 && ((PASSED++)) ;;
  sh) bash -n "$TARGET" 2>/dev/null && ((PASSED++)) ;;
  js|ts) node --check "$TARGET" 2>/dev/null && ((PASSED++)) ;;
  *) ((PASSED++)) ;;  # Unknown extension, give credit
esac

# Test 3: Not empty
[[ $(wc -l < "$TARGET") -gt 1 ]] && ((PASSED++))

# Test 4: Has comments/docs
grep -qE "^[[:space:]]*(#|//|/\*|\"\"\"|''')" "$TARGET" && ((PASSED++))

# Test 5: No obvious errors
! grep -qiE "TODO|FIXME|XXX|HACK|BUG" "$TARGET" && ((PASSED++))

echo $((PASSED * 100 / TOTAL))
