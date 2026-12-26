#!/usr/bin/env bash
# check-admin-setter-events.sh
#
# Scans every contracts/*/src/lib.rs for public admin-setter functions and
# verifies that each function body contains an event publish call.
#
# Exits 1 if any setter is found without an event publish call.

set -uo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CONTRACTS_DIR="$ROOT_DIR/contracts"

# Name patterns that identify admin-setter functions.
SETTER_PATTERN='^(set_|add_|remove_|transfer_|propose_|accept_|cancel_|pause$|unpause$|freeze$|unfreeze$|upgrade$|commit_|revoke_|clear_)'

# Patterns that indicate an event is published inside a function body.
EVENT_PATTERN='(\.publish\s*\(|events?::publish|emit_event|Event::|publish_event|env\.events\(\))'

total_setters=0
total_missing=0
missing_report=""

if [ ! -d "$CONTRACTS_DIR" ]; then
  echo "ERROR: contracts directory not found at $CONTRACTS_DIR" >&2
  exit 1
fi

for lib_file in "$CONTRACTS_DIR"/*/src/lib.rs; do
  [ -e "$lib_file" ] || continue

  contract_name="$(basename "$(dirname "$(dirname "$lib_file")")")"
  contract_missing=0
  contract_setters=0
  contract_report=""

  # Extract public function signatures and their bodies using awk.
  # We track brace depth to capture the full body of each `pub fn`.
  while IFS=$'\t' read -r fn_name body; do
    [ -n "$fn_name" ] || continue

    # Only consider admin-setter-like names.
    if ! printf '%s' "$fn_name" | grep -Eq "$SETTER_PATTERN"; then
      continue
    fi

    contract_setters=$((contract_setters + 1))
    total_setters=$((total_setters + 1))

    if ! printf '%s' "$body" | grep -Eq "$EVENT_PATTERN"; then
      contract_missing=$((contract_missing + 1))
      total_missing=$((total_missing + 1))
      contract_report="${contract_report}    - ${fn_name}\n"
    fi
  done < <(awk '
    function flush() {
      if (in_fn && fn_name != "") {
        printf "%s\t%s\n", fn_name, fn_body
      }
      in_fn = 0
      fn_name = ""
      fn_body = ""
      depth = 0
      started = 0
    }

    {
      line = $0

      if (!in_fn) {
        # Match public function declarations, possibly with generics/where clauses.
        if (line ~ /^[[:space:]]*pub[[:space:]]+fn[[:space:]]+[A-Za-z0-9_]+/) {
          match(line, /pub[[:space:]]+fn[[:space:]]+[A-Za-z0-9_]+/)
          sig = substr(line, RSTART, RLENGTH)
          sub(/^pub[[:space:]]+fn[[:space:]]+/, "", sig)
          fn_name = sig
          in_fn = 1
          fn_body = ""
          depth = 0
          started = 0
        }
      }

      if (in_fn) {
        # Accumulate body text.
        fn_body = fn_body "\n" line

        # Count braces to find the end of the function body.
        n = length(line)
        for (i = 1; i <= n; i++) {
          c = substr(line, i, 1)
          if (c == "{") {
            depth++
            started = 1
          } else if (c == "}") {
            depth--
          }
        }

        if (started && depth <= 0) {
          flush()
        }
      }
    }

    END {
      flush()
    }
  ' "$lib_file")

  if [ "$contract_missing" -gt 0 ]; then
    echo "FAIL: ${contract_name} (${contract_missing}/${contract_setters} setters missing events)"
    printf "%b" "$contract_report"
    missing_report="${missing_report}${contract_name}: ${contract_missing}\n"
  else
    echo "OK:   ${contract_name} (${contract_setters} setters, all emit events)"
  fi
done

echo ""
echo "Summary: checked ${total_setters} admin setter(s); ${total_missing} missing event publish call(s)."

if [ "$total_missing" -gt 0 ]; then
  echo ""
  echo "The following contracts have admin setters without event publishes:"
  printf "%b" "$missing_report"
  exit 1
fi

exit 0