#!/usr/bin/env bash
# Build all workspace contracts and deploy one of them to testnet, printing
# the resulting contract ID.
#
# Usage:
#   scripts/deploy-testnet.sh [--network <testnet|futurenet|local>] <allowlist-token|denylist-gate|jurisdiction-flag|rwa-token>
#   scripts/deploy-testnet.sh [--network <testnet|futurenet|local>] --multisig-example <CONTRACT_ID>
#
# Options:
#   --network <testnet|futurenet|local>   Target network (default: $STELLAR_NETWORK or "testnet").
#                                         "local" targets the local stellar/quickstart RPC.
#
# For the full RWA stack (all three primitives + rwa-token + initialize),
# prefer scripts/deploy-rwa-testnet.sh instead.
#
# The source identity is read from $STELLAR_SOURCE (an identity already set up
# via `stellar keys generate`/`stellar keys address`), defaulting to "default"
# if unset.
#
# Requires stellar-cli compatible with soroban-sdk 27 (cli ≥ 23 / ideally 27.x).
set -euo pipefail

usage() {
  cat >&2 <<EOF
Usage:
  $0 [--network <testnet|futurenet|local>] <allowlist-token|denylist-gate|jurisdiction-flag|rwa-token>
  $0 [--network <testnet|futurenet|local>] --multisig-example <CONTRACT_ID>

Options:
  --network <testnet|futurenet|local>   Target network (default: \$STELLAR_NETWORK or "testnet")
EOF
  exit 1
}

NETWORK="${STELLAR_NETWORK:-testnet}"
POSITIONAL=()

while [ "$#" -gt 0 ]; do
  case "$1" in
    --network)
      if [ "$#" -lt 2 ]; then
        echo "error: --network requires a value" >&2
        usage
      fi
      NETWORK="$2"
      shift 2
      ;;
    --network=*)
      NETWORK="${1#--network=}"
      shift
      ;;
    -h | --help)
      usage
      ;;
    *)
      POSITIONAL+=("$1")
      shift
      ;;
  esac
done

case "$NETWORK" in
  testnet | futurenet | local) ;;
  *)
    echo "error: unknown network '$NETWORK' (expected testnet, futurenet or local)" >&2
    usage
    ;;
esac

# Map the logical network name to the RPC URL / network passphrase used by
# stellar-cli. testnet and futurenet are built-in network names; local points
# at a local stellar/quickstart instance.
case "$NETWORK" in
  testnet)
    NETWORK_RPC_URL="${STELLAR_RPC_URL:-https://soroban-testnet.stellar.org}"
    NETWORK_PASSPHRASE="${STELLAR_NETWORK_PASSPHRASE:-Test SDF Network ; September 2015}"
    ;;
  futurenet)
    NETWORK_RPC_URL="${STELLAR_RPC_URL:-https://rpc-futurenet.stellar.org}"
    NETWORK_PASSPHRASE="${STELLAR_NETWORK_PASSPHRASE:-Test SDF Future Network ; October 2022}"
    ;;
  local)
    NETWORK_RPC_URL="${STELLAR_RPC_URL:-http://localhost:8000/soroban/rpc}"
    NETWORK_PASSPHRASE="${STELLAR_NETWORK_PASSPHRASE:-Standalone Network ; February 2017}"
    ;;
esac

# Arguments passed to every `stellar contract ...` invocation so the selected
# network is always used.
network_args() {
  printf '%s\n' --network "$NETWORK" --rpc-url "$NETWORK_RPC_URL" --network-passphrase "$NETWORK_PASSPHRASE"
}

if [ "${POSITIONAL[0]:-}" = "--multisig-example" ]; then
  if [ "${#POSITIONAL[@]}" -ne 2 ]; then
    echo "Usage: $0 [--network <testnet|futurenet|local>] --multisig-example <CONTRACT_ID>" >&2
    exit 1
  fi
  multisig_example "${POSITIONAL[1]}"
  exit 0
fi

if [ "${#POSITIONAL[@]}" -ne 1 ]; then
  usage
fi

CONTRACT_NAME="${POSITIONAL[0]}"

if [ "$CONTRACT_NAME" = "--multisig-example" ]; then
  if [ "$#" -ne 2 ]; then
    echo "Usage: $0 --multisig-example <CONTRACT_ID>" >&2
    exit 1
  fi
  multisig_example "$2"
  exit 0
fi

case "$CONTRACT_NAME" in
  allowlist-token | denylist-gate | jurisdiction-flag | rwa-token) ;;
  *)
    echo "error: unknown contract '$CONTRACT_NAME'" >&2
    usage
    ;;
esac

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

WASM_NAME="${CONTRACT_NAME//-/_}.wasm"
WASM_PATH="target/wasm32v1-none/release/${WASM_NAME}"
SOURCE_IDENTITY="${STELLAR_SOURCE:-default}"

echo "==> Building all contracts to wasm..."
stellar contract build

if [ ! -f "$WASM_PATH" ]; then
  echo "error: expected build artifact not found at $WASM_PATH" >&2
  exit 1
fi

echo "==> Deploying ${CONTRACT_NAME} (${WASM_PATH}) to ${NETWORK} with source '${SOURCE_IDENTITY}'..."
CONTRACT_ID="$(stellar contract deploy \
  --wasm "$WASM_PATH" \
  --source "$SOURCE_IDENTITY" \
  --network "$NETWORK" \
  --rpc-url "$NETWORK_RPC_URL" \
  --network-passphrase "$NETWORK_PASSPHRASE")"

echo "${CONTRACT_ID}"

# ---------------------------------------------------------------------------
# Record the deployed contract ID for the current release and refresh the
# README table.
#
# The release is read from [workspace.package] version in Cargo.toml unless
# overridden via $RELEASE. IDs are stored in testnet-ids.json and rendered
# into README.md by scripts/update-testnet-ids.mjs.
# ---------------------------------------------------------------------------

record_testnet_id() {
  local contract_name="$1"
  local contract_id="$2"

  local release="${RELEASE:-}"
  if [ -z "$release" ]; then
    release="$(awk '
      /^\[workspace\.package\]/ { in_section = 1; next }
      /^\[/ { in_section = 0 }
      in_section && /^[[:space:]]*version[[:space:]]*=/ {
        sub(/^[^=]*=[[:space:]]*"/, "")
        sub(/".*$/, "")
        print
        exit
      }
    ' Cargo.toml)"
  fi

  if [ -z "$release" ]; then
    echo "warning: could not determine release; skipping testnet-ids.json update" >&2
    return 0
  fi

  echo "==> Recording ${contract_name} ${contract_id} for release ${release}..."
  RELEASE="$release" CONTRACT_NAME="$contract_name" CONTRACT_ID="$contract_id" \
    node -e '
      const fs = require("fs");
      const path = "testnet-ids.json";
      const release = process.env.RELEASE;
      const name = process.env.CONTRACT_NAME;
      const id = process.env.CONTRACT_ID;
      let data = {};
      if (fs.existsSync(path)) {
        data = JSON.parse(fs.readFileSync(path, "utf8"));
      }
      if (!data[release] || typeof data[release] !== "object") {
        data[release] = {};
      }
      data[release][name] = id;
      fs.writeFileSync(path, JSON.stringify(data, null, 2) + "\n");
    '

  echo "==> Refreshing README testnet ID table..."
  node scripts/update-testnet-ids.mjs
}

if [ "$NETWORK" = "testnet" ]; then
  record_testnet_id "$CONTRACT_NAME" "$CONTRACT_ID"
else
  echo "==> Skipping testnet-ids.json/README update for non-testnet network '${NETWORK}'."
fi

# ---------------------------------------------------------------------------
# Multisig signer-rotation example (denylist-gate)
#
# The single-admin flow above only deploys the contract. The denylist-gate
# contract additionally supports a multisig authority: `initialize_multisig`
# seeds the signer set, and `add_signer`/`remove_signer` rotate it. This
# example walks through initializing a 2-of-2 multisig and then rotating one
# signer on a live testnet deployment.
#
# Run it explicitly after deploying denylist-gate:
#
#   scripts/deploy-testnet.sh denylist-gate
#   scripts/deploy-testnet.sh --multisig-example <CONTRACT_ID>
#
# Pass --network <testnet|futurenet|local> to target a different network.
#
# The signer identities are read from $STELLAR_SIGNER_A / $STELLAR_SIGNER_B
# (existing `stellar keys` identities), defaulting to "signer-a"/"signer-b".
# The rotation target is read from $STELLAR_SIGNER_C, defaulting to
# "signer-c".
# ---------------------------------------------------------------------------

multisig_example() {
  local contract_id="$1"
  local signer_a="${STELLAR_SIGNER_A:-signer-a}"
  local signer_b="${STELLAR_SIGNER_B:-signer-b}"
  local signer_c="${STELLAR_SIGNER_C:-signer-c}"

  local addr_a addr_b addr_c
  addr_a="$(stellar keys address "$signer_a")"
  addr_b="$(stellar keys address "$signer_b")"
  addr_c="$(stellar keys address "$signer_c")"

  echo "==> Initializing 2-of-2 multisig on ${contract_id}..."
  echo "    signer A: ${addr_a}"
  echo "    signer B: ${addr_b}"
  stellar contract invoke \
    --id "$contract_id" \
    --source "$signer_a" \
    --network "$NETWORK" \
    --rpc-url "$NETWORK_RPC_URL" \
    --network-passphrase "$NETWORK_PASSPHRASE" \
    -- initialize_multisig \
    --signers "[\"${addr_a}\",\"${addr_b}\"]" \
    --threshold 2

  echo "==> Rotating signer B -> C (add_signer then remove_signer)..."
  echo "    signer C: ${addr_c}"
  stellar contract invoke \
    --id "$contract_id" \
    --source "$signer_a" \
    --network "$NETWORK" \
    --rpc-url "$NETWORK_RPC_URL" \
    --network-passphrase "$NETWORK_PASSPHRASE" \
    -- add_signer \
    --signer "${addr_c}"

  stellar contract invoke \
    --id "$contract_id" \
    --source "$signer_a" \
    --network "$NETWORK" \
    --rpc-url "$NETWORK_RPC_URL" \
    --network-passphrase "$NETWORK_PASSPHRASE" \
    -- remove_signer \
    --signer "${addr_b}"

  echo "==> Signer rotation complete: [${addr_a}, ${addr_c}]"
}
