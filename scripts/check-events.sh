#!/bin/bash
# Check that storage-writing functions emit events
# Exits non-zero if violations are found

set -e

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$REPO_ROOT"

# Functions that write storage but are allowed without events
# Format: "contract:fn_name"
ALLOWLIST=(
    "allowlist-token:set_max_holders"     # Simple config setter, no audit need
    "allowlist-token:set_clawback_requires_freeze"  # Simple config setter
    "compliance-aggregator:clear_allowlist"         # No event defined for allowlist clear
    "allowlist-token:initialize"          # Initialization, not a state-changing setter
    "audit-log:initialize"                # Initialization, not a state-changing setter
    "circuit-breaker:initialize"          # Initialization, not a state-changing setter
    "compliance-aggregator:initialize"    # Initialization, not a state-changing setter
    "compliance-check:initialize"         # Initialization, not a state-changing setter
    "denylist-gate:initialize"            # Initialization, not a state-changing setter
    "jurisdiction-flag:initialize"        # Initialization, not a state-changing setter
    "multisig-admin:initialize"           # Initialization, not a state-changing setter
    "multisig-admin:initialize_with_weights"  # Initialization, not a state-changing setter
    "pausable:initialize"                 # Initialization, not a state-changing setter
    "policy-engine:initialize"            # Initialization, not a state-changing setter
)

# Contracts to check
CONTRACTS=(
    "contracts/allowlist-token"
    "contracts/audit-log"
    "contracts/circuit-breaker"
    "contracts/compliance-aggregator"
    "contracts/compliance-check"
    "contracts/denylist-gate"
    "contracts/jurisdiction-flag"
    "contracts/multisig-admin"
    "contracts/pausable"
    "contracts/policy-engine"
)

VIOLATIONS=0
VIOLATION_LIST=""

is_allowed() {
    local contract="$1"
    local fn="$2"
    for item in "${ALLOWLIST[@]}"; do
        if [[ "$item" == "$contract:$fn" ]]; then
            return 0
        fi
    done
    return 1
}

check_contract() {
    local lib_file="$1"
    local contract_name="$2"

    # Get list of public fn definitions that return Result
    # Store in temp file to avoid subshell issues
    local tmpfile=$(mktemp)
    grep -n 'pub fn [[:alnum:]_]*.*-> Result<(), Error> {' "$lib_file" > "$tmpfile" 2>/dev/null || true

    while IFS= read -r line; do
        if [[ -z "$line" ]]; then
            continue
        fi

        fn_line=$(echo "$line" | cut -d: -f1)
        fn_def=$(echo "$line" | sed 's/^.*pub fn //' | sed 's/(.*//')

        # Get function body - extract until closing brace at same indentation
        fn_body=$(sed -n "${fn_line},/^    }/p" "$lib_file" 2>/dev/null | head -n -1)

        # Check if it writes to storage
        writes_storage=false
        if echo "$fn_body" | grep -qE 'storage\(\)\.(instance|persistent)\.(set|remove)' 2>/dev/null; then
            writes_storage=true
        fi

        if [[ "$writes_storage" == "true" ]]; then
            # Check if it emits an event (publishes)
            emits_event=false
            if echo "$fn_body" | grep -q '\.publish(&env)' 2>/dev/null; then
                emits_event=true
            fi

            if [[ "$emits_event" == "false" ]]; then
                # Check allowlist
                if ! is_allowed "$contract_name" "$fn_def"; then
                    VIOLATIONS=$((VIOLATIONS + 1))
                    VIOLATION_LIST="${VIOLATION_LIST}  - ${contract_name}::${fn_def} writes storage but emits no event\n"
                fi
            fi
        fi
    done < "$tmpfile"

    rm -f "$tmpfile"
}

for contract in "${CONTRACTS[@]}"; do
    lib_file="$contract/src/lib.rs"
    if [[ ! -f "$lib_file" ]]; then
        continue
    fi

    # Get contract name from path
    contract_name=$(basename "$contract")
    check_contract "$lib_file" "$contract_name"
done

if [[ $VIOLATIONS -gt 0 ]]; then
    echo "ERROR: Found $VIOLATIONS storage-writing functions without events:"
    echo ""
    echo -e "$VIOLATION_LIST"
    echo "If these are intentional, add them to the ALLOWLIST in scripts/check-events.sh"
    exit 1
fi

echo "OK: All storage-writing functions emit events (or are allowlisted)"
exit 0