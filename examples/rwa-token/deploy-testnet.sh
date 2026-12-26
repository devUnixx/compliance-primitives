#!/usr/bin/env bash
# Build and deploy the full RWA reference stack to Stellar testnet:
#   allowlist-token, denylist-gate, jurisdiction-flag, rwa-token
#
# Prints a shell-friendly summary of all contract IDs. Redeploy after a
# testnet reset by re-running this script and updating TESTNET.md.
#
# Usage:
#   STELLAR_SOURCE=<identity> ./deploy-testnet.sh [--network <testnet|futurenet|local>]
#
# Options:
#   --network <name>             Target network: testnet (default), futurenet, or local
#   -h, --help                   Show this help text
#
# Optional environment variables:
#   STELLAR_NETWORK=testnet      Default network if --network is not passed
#   ALLOWED_CODES='["US","CA"]'  — JSON array passed to rwa-token initialize
#
set -euo pipefail

# Resolve repo root relative to this script's directory
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"
cd "$REPO_ROOT"

usage() {
  cat <<'USAGE'
Usage: deploy-testnet.sh [--network <testnet|futurenet|local>]

Build and deploy the full RWA reference stack.

Options:
  --network <name>   Target network: testnet (default), futurenet, or local
  -h, --help         Show this help text

Environment:
  STELLAR_SOURCE     Stellar identity used as source (default: default)
  STELLAR_NETWORK    Default network when --network is not passed (default: testnet)
  ALLOWED_CODES      JSON array passed to rwa-token initialize
USAGE
}

SOURCE_IDENTITY="${STELLAR_SOURCE:-default}"
NETWORK="${STELLAR_NETWORK:-testnet}"
ALLOWED_CODES="${ALLOWED_CODES:-[\"US\",\"CA\"]}"

while [ "$#" -gt 0 ]; do
  case "$1" in
    --network)
      if [ "$#" -lt 2 ]; then
        echo "error: --network requires a value (testnet, futurenet, or local)" >&2
        exit 1
      fi
      NETWORK="$2"
      shift 2
      ;;
    --network=*)
      NETWORK="${1#--network=}"
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "error: unknown argument: $1" >&2
      usage >&2
      exit 1
      ;;
  esac
done

case "$NETWORK" in
  testnet)
    RPC_URL="${STELLAR_RPC_URL:-https://soroban-testnet.stellar.org}"
    NETWORK_PASSPHRASE="${STELLAR_NETWORK_PASSPHRASE:-Test SDF Network ; September 2015}"
    ;;
  futurenet)
    RPC_URL="${STELLAR_RPC_URL:-https://rpc-futurenet.stellar.org}"
    NETWORK_PASSPHRASE="${STELLAR_NETWORK_PASSPHRASE:-Test SDF Future Network ; October 2022}"
    ;;
  local)
    RPC_URL="${STELLAR_RPC_URL:-http://localhost:8000/soroban/rpc}"
    NETWORK_PASSPHRASE="${STELLAR_NETWORK_PASSPHRASE:-Standalone Network ; February 2017}"
    ;;
  *)
    echo "error: unsupported network '$NETWORK' (expected: testnet, futurenet, or local)" >&2
    exit 1
    ;;
esac

need_wasm() {
  local path="$1"
  if [ ! -f "$path" ]; then
    echo "error: expected build artifact not found at $path" >&2
    exit 1
  fi
}

deploy_one() {
  local label="$1"
  local wasm="$2"
  echo "==> Deploying ${label}..." >&2
  stellar contract deploy \
    --wasm "$wasm" \
    --source "$SOURCE_IDENTITY" \
    --rpc-url "$RPC_URL" \
    --network-passphrase "$NETWORK_PASSPHRASE"
}

echo "==> Building workspace contracts to wasm..."
stellar contract build

ALLOWLIST_WASM="target/wasm32v1-none/release/allowlist_token.wasm"
GATE_WASM="target/wasm32v1-none/release/denylist_gate.wasm"
JURISDICTION_WASM="target/wasm32v1-none/release/jurisdiction_flag.wasm"
RWA_WASM="target/wasm32v1-none/release/rwa_token.wasm"

need_wasm "$ALLOWLIST_WASM"
need_wasm "$GATE_WASM"
need_wasm "$JURISDICTION_WASM"
need_wasm "$RWA_WASM"

ALLOWLIST_ID="$(deploy_one allowlist-token "$ALLOWLIST_WASM")"
GATE_ID="$(deploy_one denylist-gate "$GATE_WASM")"
JURISDICTION_ID="$(deploy_one jurisdiction-flag "$JURISDICTION_WASM")"
RWA_ID="$(deploy_one rwa-token "$RWA_WASM")"

UNDERLYING_PLACEHOLDER="$ALLOWLIST_ID"
ISSUER="$(stellar keys address "$SOURCE_IDENTITY")"

echo "==> Initializing allowlist-token..."
stellar contract invoke \
  --id "$ALLOWLIST_ID" \
  --source "$SOURCE_IDENTITY" \
  --rpc-url "$RPC_URL" \
  --network-passphrase "$NETWORK_PASSPHRASE" \
  -- \
  initialize \
  --admin "$ISSUER" \
  --token "$UNDERLYING_PLACEHOLDER"

echo "==> Initializing denylist-gate..."
stellar contract invoke \
  --id "$GATE_ID" \
  --source "$SOURCE_IDENTITY" \
  --rpc-url "$RPC_URL" \
  --network-passphrase "$NETWORK_PASSPHRASE" \
  -- \
  initialize \
  --admin "$ISSUER"

echo "==> Initializing jurisdiction-flag..."
stellar contract invoke \
  --id "$JURISDICTION_ID" \
  --source "$SOURCE_IDENTITY" \
  --rpc-url "$RPC_URL" \
  --network-passphrase "$NETWORK_PASSPHRASE" \
  -- \
  initialize \
  --issuer "$ISSUER"

echo "==> Initializing rwa-token..."
stellar contract invoke \
  --id "$RWA_ID" \
  --source "$SOURCE_IDENTITY" \
  --rpc-url "$RPC_URL" \
  --network-passphrase "$NETWORK_PASSPHRASE" \
  -- \
  initialize \
  --allowlist "$ALLOWLIST_ID" \
  --gate "$GATE_ID" \
  --jurisdiction "$JURISDICTION_ID" \
  --allowed_codes "$ALLOWED_CODES"

cat <<EOF

============================================================
RWA reference deployment ($NETWORK)
============================================================
RPC URL:            $RPC_URL
Issuer / admin:     $ISSUER
allowlist-token:    $ALLOWLIST_ID
denylist-gate:      $GATE_ID
jurisdiction-flag:  $JURISDICTION_ID
rwa-token:          $RWA_ID
allowed_codes:      $ALLOWED_CODES
============================================================
EOF

if [ "$NETWORK" = "testnet" ]; then
  echo "Copy these IDs into examples/rwa-token/TESTNET.md after deploy."
else
  echo "Deployment complete on $NETWORK. Record these IDs wherever your $NETWORK environment is documented."
fi
