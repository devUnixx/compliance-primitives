#!/bin/bash
# Check that EVENTS.md matches the #[contractevent] definitions in source files
# Exit code 0 = pass, 1 = fail

set -e

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(dirname "$SCRIPT_DIR")"
EVENTS_MD="$REPO_ROOT/EVENTS.md"

echo "Checking EVENTS.md against #[contractevent] definitions..."

# Find all #[contractevent] struct definitions in contracts
# Pattern: #[contractevent] followed 2-3 lines later by pub struct EventName
src_events=$(grep -r '#\[contractevent\]' "$REPO_ROOT/contracts" --include="*.rs" -A3 | \
    grep 'pub struct' | sed 's/.*pub struct \([A-Za-z_][A-Za-z0-9_]*\).*/\1/' | sort -u)

src_count=$(echo "$src_events" | grep -c . || echo "0")
echo "Found $src_count events in source files"

# Check for events in docs by looking for #### `EventName` headers
md_events=$(grep -E '^#### ' "$EVENTS_MD" | sed -E "s/^#### \`([A-Za-z_][A-Za-z0-9_]*)\`.*/\1/" | sort -u)

md_count=$(echo "$md_events" | grep -c . || echo "0")
echo "Found $md_count events documented in EVENTS.md"

errors=0

# Check for events in source but not in docs
while IFS= read -r event; do
    event_lower=$(echo "$event" | tr '[:upper:]' '[:lower:]')
    md_events_lower=$(echo "$md_events" | tr '[:upper:]' '[:lower:]')

    if ! echo "$md_events_lower" | grep -qi "^${event_lower}$"; then
        echo "ERROR: Event '$event' defined in source but not documented in EVENTS.md"
        errors=$((errors + 1))
    fi
done <<< "$src_events"

# Check for events in docs but not in source
while IFS= read -r event; do
    event_lower=$(echo "$event" | tr '[:upper:]' '[:lower:]')
    src_events_lower=$(echo "$src_events" | tr '[:upper:]' '[:lower:]')

    if ! echo "$src_events_lower" | grep -qi "^${event_lower}$"; then
        echo "ERROR: Event '$event' documented in EVENTS.md but not defined in source"
        errors=$((errors + 1))
    fi
done <<< "$md_events"

if [ $errors -eq 0 ]; then
    echo "SUCCESS: All events are documented correctly."
    exit 0
else
    echo "FAILED: Found $errors issue(s). Please update EVENTS.md."
    exit 1
fi