'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawnSync } = require('node:child_process');

const cli = path.resolve(__dirname, 'compliance-cli');

test('dry-run allowlist add reads contract ID from env config', () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'compliance-cli-'));
  const config = path.join(dir, 'contracts.env');
  fs.writeFileSync(config,
    'ALLOWLIST_CONTRACT_ID=CALLOW\nDENYLIST_CONTRACT_ID=CDENY\n' +
    'JURISDICTION_CONTRACT_ID=CJUR\nSTELLAR_NETWORK=testnet\n');

  const result = spawnSync(process.execPath, [
    cli, '--config', config, '--admin', 'GADMIN', '--source', 'admin-key',
    '--dry-run', 'allowlist', 'add', 'GUSER',
  ], { encoding: 'utf8' });

  assert.equal(result.status, 0);
  assert.match(result.stdout, /--id CALLOW/);
  assert.match(result.stdout, /add_to_allowlist/);
  assert.match(result.stdout, /--address GUSER/);
});

test('denylist remove emits the denylist contract invocation', () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'compliance-cli-'));
  const config = path.join(dir, 'contracts.json');
  fs.writeFileSync(config, JSON.stringify({
    denylist: { contract_id: 'CDENY' },
  }));

  const result = spawnSync(process.execPath, [
    cli, '--config', config, '--admin', 'GADMIN', '--source', 'admin-key',
    '--dry-run', 'denylist', 'remove', 'GUSER',
  ], { encoding: 'utf8' });

  assert.equal(result.status, 0);
  assert.match(result.stdout, /--id CDENY/);
  assert.match(result.stdout, /remove_from_denylist/);
});

test('jurisdiction set rejects a missing code', () => {
  const result = spawnSync(process.execPath, [
    cli, 'jurisdiction', 'set', 'GUSER',
  ], { encoding: 'utf8' });

  assert.notEqual(result.status, 0);
});

function writeConfig(dir) {
  const config = path.join(dir, 'contracts.env');
  fs.writeFileSync(config,
    'ALLOWLIST_CONTRACT_ID=CALLOW\nDENYLIST_CONTRACT_ID=CDENY\n' +
    'JURISDICTION_CONTRACT_ID=CJUR\nSTELLAR_NETWORK=testnet\n');
  return config;
}

const jsonDryRunCases = [
  {
    name: 'allowlist add',
    args: ['allowlist', 'add', 'GUSER'],
    contractId: 'CALLOW',
    method: 'add_to_allowlist',
    expectedArgs: ['GUSER'],
  },
  {
    name: 'allowlist remove',
    args: ['allowlist', 'remove', 'GUSER'],
    contractId: 'CALLOW',
    method: 'remove_from_allowlist',
    expectedArgs: ['GUSER'],
  },
  {
    name: 'denylist add',
    args: ['denylist', 'add', 'GUSER'],
    contractId: 'CDENY',
    method: 'add_to_denylist',
    expectedArgs: ['GUSER'],
  },
  {
    name: 'denylist remove',
    args: ['denylist', 'remove', 'GUSER'],
    contractId: 'CDENY',
    method: 'remove_from_denylist',
    expectedArgs: ['GUSER'],
  },
  {
    name: 'jurisdiction set',
    args: ['jurisdiction', 'set', 'GUSER', 'US'],
    contractId: 'CJUR',
    method: 'set_jurisdiction',
    expectedArgs: ['GUSER', 'US'],
  },
  {
    name: 'jurisdiction add',
    args: ['jurisdiction', 'add', 'GUSER', 'US'],
    contractId: 'CJUR',
    method: 'add_jurisdiction',
    expectedArgs: ['GUSER', 'US'],
  },
  {
    name: 'jurisdiction remove',
    args: ['jurisdiction', 'remove', 'GUSER', 'US'],
    contractId: 'CJUR',
    method: 'remove_jurisdiction',
    expectedArgs: ['GUSER', 'US'],
  },
  {
    name: 'freeze',
    args: ['freeze', 'GUSER'],
    contractId: 'CALLOW',
    method: 'freeze',
    expectedArgs: ['GUSER'],
  },
  {
    name: 'pause',
    args: ['pause'],
    contractId: 'CALLOW',
    method: 'pause',
    expectedArgs: [],
  },
];

for (const c of jsonDryRunCases) {
  test(`--json dry-run ${c.name} emits parseable JSON only`, () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'compliance-cli-'));
    const config = writeConfig(dir);

    const result = spawnSync(process.execPath, [
      cli, '--config', config, '--admin', 'GADMIN', '--source', 'admin-key',
      '--dry-run', '--json', ...c.args,
    ], { encoding: 'utf8' });

    assert.equal(result.status, 0, result.stderr);
    assert.equal(result.stderr, '');

    let payload;
    assert.doesNotThrow(() => { payload = JSON.parse(result.stdout); },
      `stdout was not valid JSON: ${result.stdout}`);

    const serialized = JSON.stringify(payload);
    assert.match(serialized, new RegExp(c.contractId));
    assert.match(serialized, new RegExp(c.method));
    for (const arg of c.expectedArgs) {
      assert.match(serialized, new RegExp(arg));
    }
    assert.doesNotMatch(result.stdout, /--id /);
  });
}

test('--json reports a parseable error payload when contract ID is missing', () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'compliance-cli-'));
  const config = path.join(dir, 'contracts.env');
  fs.writeFileSync(config, 'STELLAR_NETWORK=testnet\n');

  const result = spawnSync(process.execPath, [
    cli, '--config', config, '--admin', 'GADMIN', '--source', 'admin-key',
    '--dry-run', '--json', 'allowlist', 'add', 'GUSER',
  ], { encoding: 'utf8' });

  assert.notEqual(result.status, 0);
  let payload;
  assert.doesNotThrow(() => { payload = JSON.parse(result.stdout); },
    `stdout was not valid JSON: ${result.stdout}`);
  assert.ok(payload.error, 'expected an error field in JSON payload');
});

test('--json reports a parseable error payload when admin is missing', () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'compliance-cli-'));
  const config = writeConfig(dir);

  const result = spawnSync(process.execPath, [
    cli, '--config', config, '--source', 'admin-key',
    '--dry-run', '--json', 'allowlist', 'add', 'GUSER',
  ], { encoding: 'utf8' });

  assert.notEqual(result.status, 0);
  let payload;
  assert.doesNotThrow(() => { payload = JSON.parse(result.stdout); },
    `stdout was not valid JSON: ${result.stdout}`);
  assert.ok(payload.error, 'expected an error field in JSON payload');
});
