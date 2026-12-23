#!/usr/bin/env bash
# check-events-doc.sh
#
# Verifies that every event emitted in the contract sources is documented in
# EVENTS.md. Exits non-zero and lists the missing events if any are
# undocumented.
#
# Usage: scripts/check-events-doc.sh [repo-root]
#
# Detection strategy:
#   1. `#[contractevent]` annotated structs (Soroban contract events).
#   2. Event topics passed to `env.events().publish(...)`:
#        - `symbol_short!("topic")`
#        - `Symbol::new(&env, "topic")`
#        - `(Symbol::new(&env, "topic"), ...)` tuples
#   3. Event struct names used directly in `env.events().publish(...)`.
#
# Each detected event name is normalized (lowercase, non-alphanumerics removed)
# and matched against the normalized contents of EVENTS.md, so minor formatting
# differences (backticks, snake_case vs kebab-case, etc.) do not cause false
# positives.

set -euo pipefail

REPO_ROOT="${1:-$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)}"
DOC_FILE="${REPO_ROOT}/EVENTS.md"

if [[ ! -f "${DOC_FILE}" ]]; then
  echo "error: EVENTS.md not found at ${DOC_FILE}" >&2
  exit 1
fi

# Collect contract source files.
mapfile -t SOURCE_FILES < <(find "${REPO_ROOT}/contracts" -type f -path '*/src/*.rs' 2>/dev/null | sort)

if [[ ${#SOURCE_FILES[@]} -eq 0 ]]; then
  echo "error: no contract source files found under ${REPO_ROOT}/contracts/*/src/*.rs" >&2
  exit 1
fi

# Normalize a string: lowercase, strip everything that is not a-z0-9.
normalize() {
  printf '%s' "$1" | tr '[:upper:]' '[:lower:]' | tr -cd 'a-z0-9'
}

# Build a normalized haystack of EVENTS.md.
DOC_NORMALIZED="$(normalize "$(cat "${DOC_FILE}")")"

# Temporary file for collected event names (one per line).
EVENTS_TMP="$(mktemp)"
trap 'rm -f "${EVENTS_TMP}"' EXIT

# --- 1. #[contractevent] structs -------------------------------------------
# Matches:
#   #[contractevent]
#   pub struct FooEvent { ... }
#   #[contractevent(data_format = "single-value")]
#   pub struct Bar { ... }
for f in "${SOURCE_FILES[@]}"; do
  awk '
    /#\[contractevent/ { pending = 1; next }
    pending && /^[[:space:]]*(pub[[:space:]]+)?struct[[:space:]]+[A-Za-z_][A-Za-z0-9_]*/ {
      match($0, /struct[[:space:]]+[A-Za-z_][A-Za-z0-9_]*/)
      name = substr($0, RSTART, RLENGTH)
      sub(/^struct[[:space:]]+/, "", name)
      print name
      pending = 0
      next
    }
    pending && /^[[:space:]]*#\[/ { next }
    pending && /^[[:space:]]*$/ { next }
    { pending = 0 }
  ' "$f" >> "${EVENTS_TMP}"
done

# --- 2. symbol_short!("...") and Symbol::new(&env, "...") -----------------
for f in "${SOURCE_FILES[@]}"; do
  # symbol_short!("topic")
  grep -oE 'symbol_short!\([[:space:]]*"[^"]+"' "$f" 2>/dev/null \
    | sed -E 's/.*"([^"]+)"/\1/' >> "${EVENTS_TMP}" || true

  # Symbol::new(&env, "topic")
  grep -oE 'Symbol::new\([[:space:]]*&[A-Za-z_][A-Za-z0-9_]*[[:space:]]*,[[:space:]]*"[^"]+"' "$f" 2>/dev/null \
    | sed -E 's/.*"([^"]+)"/\1/' >> "${EVENTS_TMP}" || true
done

# --- 3. Event struct names used in env.events().publish(...) --------------
# Capture the first argument of publish(...) when it looks like a struct
# identifier (PascalCase) rather than a Symbol/symbol_short expression.
for f in "${SOURCE_FILES[@]}"; do
  grep -oE 'events\(\)[[:space:]]*\.[[:space:]]*publish\([[:space:]]*\(?[[:space:]]*[A-Z][A-Za-z0-9_]*' "$f" 2>/dev/null \
    | sed -E 's/.*publish\([[:space:]]*\(?[[:space:]]*//' >> "${EVENTS_TMP}" || true
done

# Deduplicate and sort.
mapfile -t EVENTS < <(sort -u "${EVENTS_TMP}" | sed '/^[[:space:]]*$/d')

if [[ ${#EVENTS[@]} -eq 0 ]]; then
  echo "No events detected in contract sources; nothing to check."
  exit 0
fi

MISSING=()
for event in "${EVENTS[@]}"; do
  norm="$(normalize "${event}")"
  if [[ -z "${norm}" ]]; then
    continue
  fi
  if [[ "${DOC_NORMALIZED}" != *"${norm}"* ]]; then
    MISSING+=("${event}")
  fi
done

if [[ ${#MISSING[@]} -gt 0 ]]; then
  echo "error: the following events are emitted in code but not documented in EVENTS.md:" >&2
  for event in "${MISSING[@]}"; do
    echo "  - ${event}" >&2
  done
  echo "" >&2
  echo "Please add them to EVENTS.md." >&2
  exit 1
fi

echo "OK: all ${#EVENTS[@]} detected events are documented in EVENTS.md."
exit 0