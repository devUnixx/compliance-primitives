/**
 * dry-run.ts — simulate a policy-engine check without submitting a transaction.
 *
 * This script demonstrates how to call the policy engine's `evaluate_dry_run`
 * entry point from JavaScript/TypeScript using @stellar/stellar-sdk. It builds
 * a transaction that invokes `evaluate_dry_run`, simulates it with
 * `simulateTransaction`, decodes the returned verdict, and prints the result.
 * Nothing is submitted to the network.
 *
 * Required environment variables (see .env.example):
 *   POLICY_ENGINE_CONTRACT_ID  Contract ID of the deployed policy engine
 *   FROM_ADDRESS               Stellar address the check is evaluated for
 *   TO_ADDRESS                 Destination address of the simulated transfer
 *   AMOUNT                     Transfer amount (in stroops / base units)
 *   RPC_URL                    Soroban RPC endpoint (default: testnet)
 *   NETWORK_PASSPHRASE         Network passphrase (default: testnet)
 *   SOURCE_SECRET              Optional secret key for the transaction source;
 *                              if omitted a random keypair is generated
 *
 * Usage:
 *   cp .env.example .env   # fill in the values above
 *   npx ts-node dry-run.ts
 */

import "dotenv/config";
import {
  Address,
  Contract,
  Keypair,
  Networks,
  TransactionBuilder,
  nativeToScVal,
  scValToNative,
  rpc,
  xdr,
} from "@stellar/stellar-sdk";

const RPC_URL = process.env.RPC_URL ?? "https://soroban-testnet.stellar.org";
const NETWORK_PASSPHRASE =
  process.env.NETWORK_PASSPHRASE ?? Networks.TESTNET;

function requireEnv(name: string): string {
  const value = process.env[name];
  if (!value) {
    throw new Error(`Missing required environment variable: ${name}`);
  }
  return value;
}

async function main(): Promise<void> {
  const contractId = requireEnv("POLICY_ENGINE_CONTRACT_ID");
  const fromAddress = requireEnv("FROM_ADDRESS");
  const toAddress = requireEnv("TO_ADDRESS");
  const amountRaw = requireEnv("AMOUNT");

  const amount = BigInt(amountRaw);
  if (amount < 0n) {
    throw new Error("AMOUNT must be a non-negative integer");
  }

  const sourceKeypair = process.env.SOURCE_SECRET
    ? Keypair.fromSecret(process.env.SOURCE_SECRET)
    : Keypair.random();
  const sourceAccount = sourceKeypair.publicKey();

  const server = new rpc.Server(RPC_URL);
  const contract = new Contract(contractId);

  // Build the `evaluate_dry_run` invocation. The entry point takes the
  // addresses and amount involved in the proposed transfer and returns a
  // verdict describing whether the policy would allow it.
  const call = contract.call(
    "evaluate_dry_run",
    Address.fromString(fromAddress).toScVal(),
    Address.fromString(toAddress).toScVal(),
    nativeToScVal(amount, { type: "i128" }),
  );

  const account = await server.getAccount(sourceAccount);

  const tx = new TransactionBuilder(account, {
    fee: "100",
    networkPassphrase: NETWORK_PASSPHRASE,
  })
    .addOperation(call)
    .setTimeout(30)
    .build();

  const simulation = await server.simulateTransaction(tx);

  if (rpc.Api.isSimulationError(simulation)) {
    console.error("Simulation failed:", simulation.error);
    process.exitCode = 1;
    return;
  }

  const result = simulation.result;
  if (!result) {
    console.error("Simulation returned no result");
    process.exitCode = 1;
    return;
  }

  const verdict = decodeVerdict(result.retval);

  console.log("Dry-run verdict:");
  console.log(JSON.stringify(verdict, (_key, value) =>
    typeof value === "bigint" ? value.toString() : value, 2));
}

/**
 * Decode the `evaluate_dry_run` return value into a plain object.
 *
 * The contract returns a map (or a tuple/struct) describing the verdict.
 * We convert the ScVal to native JS values and normalize common field names
 * so the output is easy to read regardless of the exact contract shape.
 */
function decodeVerdict(retval: xdr.ScVal): Record<string, unknown> {
  const native = scValToNative(retval);

  if (native === null || native === undefined) {
    return { allowed: false, reason: "empty result" };
  }

  if (typeof native !== "object") {
    return { value: native };
  }

  // Maps decode to plain objects; structs/tuples may decode to arrays.
  if (Array.isArray(native)) {
    return { values: native };
  }

  return native as Record<string, unknown>;
}

main().catch((err) => {
  console.error(err instanceof Error ? err.message : err);
  process.exitCode = 1;
});