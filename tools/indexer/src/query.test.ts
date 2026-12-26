import { test, afterEach } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { ComplianceDb, RawEvent } from './db.js';
import { runQuery } from './query.js';

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

interface CapturedRun {
  stdout: string;
  stderr: string;
  exitCode: number | undefined;
  error: unknown;
}

const tempDirs: string[] = [];

function makeTempDir(): string {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'indexer-query-test-'));
  tempDirs.push(dir);
  return dir;
}

function cleanupTempDirs(): void {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop()!;
    try {
      fs.rmSync(dir, { recursive: true, force: true });
    } catch {
      // ignore cleanup failures
    }
  }
}

afterEach(() => {
  cleanupTempDirs();
});

class ExitSentinel extends Error {
  code: number | undefined;
  constructor(code: number | undefined) {
    super(`process.exit(${code})`);
    this.name = 'ExitSentinel';
    this.code = code;
  }
}

/**
 * Runs runQuery while capturing console output and intercepting process.exit.
 * process.exit is stubbed to throw an ExitSentinel so the test process survives.
 */
async function captureRun(argv: string[]): Promise<CapturedRun> {
  const stdoutChunks: string[] = [];
  const stderrChunks: string[] = [];

  const origLog = console.log;
  const origError = console.error;
  const origWarn = console.warn;
  const origExit = process.exit;

  const format = (args: unknown[]): string =>
    args
      .map((a) => (typeof a === 'string' ? a : safeStringify(a)))
      .join(' ');

  console.log = (...args: unknown[]) => {
    stdoutChunks.push(format(args));
  };
  console.error = (...args: unknown[]) => {
    stderrChunks.push(format(args));
  };
  console.warn = (...args: unknown[]) => {
    stderrChunks.push(format(args));
  };
  (process as unknown as { exit: (code?: number) => never }).exit = (
    code?: number,
  ): never => {
    throw new ExitSentinel(code);
  };

  let exitCode: number | undefined;
  let error: unknown;

  try {
    await runQuery(argv);
  } catch (err) {
    if (err instanceof ExitSentinel) {
      exitCode = err.code;
    } else {
      error = err;
    }
  } finally {
    console.log = origLog;
    console.error = origError;
    console.warn = origWarn;
    (process as unknown as { exit: (code?: number) => never }).exit = origExit;
  }

  return {
    stdout: stdoutChunks.join('\n'),
    stderr: stderrChunks.join('\n'),
    exitCode,
    error,
  };
}

function safeStringify(value: unknown): string {
  try {
    return JSON.stringify(value);
  } catch {
    return String(value);
  }
}

// ---------------------------------------------------------------------------
// Fixture
// ---------------------------------------------------------------------------

const ADDRESS = 'GAAZI4TCR3TY5OJHCTJC2A4QSY6CJWJH5IAJTGKIN2ER7LBNVKOCCWN7';
const OTHER_ADDRESS = 'GBRPYHIL2CI3FNQ4BXLFMNDLFJUNPU2HY3ZMFSHONUCEOASW7QC7OX2H';
const CONTRACT_A = 'CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAABSC4';
const CONTRACT_B = 'CBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBSC4';

function seedEvents(dbPath: string): void {
  const db = new ComplianceDb(dbPath);
  try {
    const events: RawEvent[] = [
      {
        ledger: 100,
        timestamp: '2024-01-01T00:00:00Z',
        contract: CONTRACT_A,
        type: 'transfer',
        address: ADDRESS,
        addressTo: OTHER_ADDRESS,
        amount: '1000',
        jurisdiction: 'US',
        kind: 'token',
        source: 'horizon',
        detail: 'first transfer',
      },
      {
        ledger: 101,
        timestamp: '2024-01-02T00:00:00Z',
        contract: CONTRACT_A,
        type: 'mint',
        address: ADDRESS,
        amount: '500',
        jurisdiction: 'EU',
        kind: 'token',
        source: 'horizon',
        detail: 'mint event',
      },
      {
        ledger: 102,
        timestamp: '2024-01-03T00:00:00Z',
        contract: CONTRACT_B,
        type: 'transfer',
        address: ADDRESS,
        addressTo: OTHER_ADDRESS,
        amount: '250',
        jurisdiction: 'US',
        kind: 'token',
        source: 'horizon',
        detail: 'second transfer',
      },
      {
        ledger: 103,
        timestamp: '2024-01-04T00:00:00Z',
        contract: CONTRACT_B,
        type: 'burn',
        address: OTHER_ADDRESS,
        amount: '75',
        jurisdiction: 'US',
        kind: 'token',
        source: 'horizon',
        detail: 'burn event',
      },
    ];
    for (const ev of events) {
      db.insertEvent(ev);
    }
  } finally {
    db.close();
  }
}

function createSeededDb(): string {
  const dir = makeTempDir();
  const dbPath = path.join(dir, 'compliance.db');
  seedEvents(dbPath);
  return dbPath;
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

test('happy path: human-readable output for a matching address', async () => {
  const dbPath = createSeededDb();
  const result = await captureRun(['--address', ADDRESS, '--db', dbPath]);

  assert.equal(result.error, undefined);
  assert.equal(result.exitCode, undefined);
  assert.equal(result.stderr, '');

  const out = result.stdout;
  // Header
  assert.match(out, /Compliance events for/i);
  assert.ok(out.includes(ADDRESS), 'output should include queried address');

  // Event fields
  assert.ok(out.includes('100'), 'ledger 100 should be shown');
  assert.ok(out.includes('2024-01-01T00:00:00Z'), 'timestamp should be shown');
  assert.ok(out.includes(CONTRACT_A), 'contract should be shown');
  assert.ok(out.includes('transfer'), 'type should be shown');
  assert.ok(out.includes(OTHER_ADDRESS), 'addressTo should be shown');
  assert.ok(out.includes('1000'), 'amount should be shown');
  assert.ok(out.includes('US'), 'jurisdiction should be shown');
  assert.ok(out.includes('token'), 'kind should be shown');
  assert.ok(out.includes('horizon'), 'source should be shown');
  assert.ok(out.includes('first transfer'), 'detail should be shown');

  // Only events for ADDRESS should appear (3 of them), not the burn for OTHER_ADDRESS
  assert.ok(out.includes('mint event'));
  assert.ok(out.includes('second transfer'));
  assert.ok(!out.includes('burn event'));
});

test('--json output produces valid JSON matching queried events', async () => {
  const dbPath = createSeededDb();
  const result = await captureRun([
    '--address',
    ADDRESS,
    '--db',
    dbPath,
    '--json',
  ]);

  assert.equal(result.error, undefined);
  assert.equal(result.exitCode, undefined);

  const parsed = JSON.parse(result.stdout);
  const events = Array.isArray(parsed) ? parsed : parsed.events ?? parsed.results;
  assert.ok(Array.isArray(events), 'JSON output should contain an array of events');
  assert.equal(events.length, 3);

  const ledgers = events.map((e: { ledger: number }) => e.ledger).sort((a: number, b: number) => a - b);
  assert.deepEqual(ledgers, [100, 101, 102]);

  for (const ev of events) {
    assert.equal(ev.address, ADDRESS);
  }
});

test('empty result set prints the no-events message', async () => {
  const dbPath = createSeededDb();
  const result = await captureRun([
    '--address',
    'GZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZ',
    '--db',
    dbPath,
  ]);

  assert.equal(result.error, undefined);
  assert.equal(result.exitCode, undefined);
  assert.match(result.stdout, /No compliance events found/i);
});

test('filtering by --contract', async () => {
  const dbPath = createSeededDb();
  const result = await captureRun([
    '--address',
    ADDRESS,
    '--db',
    dbPath,
    '--contract',
    CONTRACT_B,
    '--json',
  ]);

  assert.equal(result.error, undefined);
  const parsed = JSON.parse(result.stdout);
  const events = Array.isArray(parsed) ? parsed : parsed.events ?? parsed.results;
  assert.equal(events.length, 1);
  assert.equal(events[0].ledger, 102);
  assert.equal(events[0].contract, CONTRACT_B);
});

test('filtering by --type', async () => {
  const dbPath = createSeededDb();
  const result = await captureRun([
    '--address',
    ADDRESS,
    '--db',
    dbPath,
    '--type',
    'mint',
    '--json',
  ]);

  assert.equal(result.error, undefined);
  const parsed = JSON.parse(result.stdout);
  const events = Array.isArray(parsed) ? parsed : parsed.events ?? parsed.results;
  assert.equal(events.length, 1);
  assert.equal(events[0].ledger, 101);
  assert.equal(events[0].type, 'mint');
});

test('filtering by --contract and --type combined', async () => {
  const dbPath = createSeededDb();
  const result = await captureRun([
    '--address',
    ADDRESS,
    '--db',
    dbPath,
    '--contract',
    CONTRACT_A,
    '--type',
    'transfer',
    '--json',
  ]);

  assert.equal(result.error, undefined);
  const parsed = JSON.parse(result.stdout);
  const events = Array.isArray(parsed) ? parsed : parsed.events ?? parsed.results;
  assert.equal(events.length, 1);
  assert.equal(events[0].ledger, 100);
  assert.equal(events[0].contract, CONTRACT_A);
  assert.equal(events[0].type, 'transfer');
});

test('pagination via --limit and --offset', async () => {
  const dbPath = createSeededDb();

  // limit 2 -> should show first 2 and a hint
  const limited = await captureRun([
    '--address',
    ADDRESS,
    '--db',
    dbPath,
    '--limit',
    '2',
  ]);
  assert.equal(limited.error, undefined);
  assert.match(limited.stdout, /Showing first 2 results/i);
  assert.ok(limited.stdout.includes('100'));
  assert.ok(limited.stdout.includes('101'));
  assert.ok(!limited.stdout.includes('102'));

  // offset 1, limit 2 -> should show events 101 and 102
  const offset = await captureRun([
    '--address',
    ADDRESS,
    '--db',
    dbPath,
    '--limit',
    '2',
    '--offset',
    '1',
  ]);
  assert.equal(offset.error, undefined);
  assert.match(offset.stdout, /offset/i);
  assert.ok(offset.stdout.includes('101'));
  assert.ok(offset.stdout.includes('102'));
  assert.ok(!offset.stdout.includes('100'));
});

test('argument validation: missing --address', async () => {
  const dbPath = createSeededDb();
  const result = await captureRun(['--db', dbPath]);

  assert.ok(result.exitCode !== undefined && result.exitCode !== 0);
  assert.match(result.stderr, /address/i);
});

test('argument validation: missing values for flags', async () => {
  const dbPath = createSeededDb();
  const cases: Array<[string, string[]]> = [
    ['--address', ['--address']],
    ['--db', ['--address', ADDRESS, '--db']],
    ['--contract', ['--address', ADDRESS, '--db', dbPath, '--contract']],
    ['--type', ['--address', ADDRESS, '--db', dbPath, '--type']],
    ['--limit', ['--address', ADDRESS, '--db', dbPath, '--limit']],
    ['--offset', ['--address', ADDRESS, '--db', dbPath, '--offset']],
  ];

  for (const [flag, argv] of cases) {
    const result = await captureRun(argv);
    assert.ok(
      result.exitCode !== undefined && result.exitCode !== 0,
      `expected non-zero exit for missing value of ${flag}`,
    );
    assert.match(
      result.stderr,
      new RegExp(flag.replace(/^--/, ''), 'i'),
      `expected error mentioning ${flag}`,
    );
  }
});

test('argument validation: invalid --limit values', async () => {
  const dbPath = createSeededDb();
  for (const bad of ['0', '-1', 'abc', '1.5']) {
    const result = await captureRun([
      '--address',
      ADDRESS,
      '--db',
      dbPath,
      '--limit',
      bad,
    ]);
    assert.ok(
      result.exitCode !== undefined && result.exitCode !== 0,
      `expected non-zero exit for --limit ${bad}`,
    );
    assert.match(result.stderr, /limit/i);
  }
});

test('argument validation: invalid --offset values', async () => {
  const dbPath = createSeededDb();
  for (const bad of ['-1', 'abc', '1.5']) {
    const result = await captureRun([
      '--address',
      ADDRESS,
      '--db',
      dbPath,
      '--offset',
      bad,
    ]);
    assert.ok(
      result.exitCode !== undefined && result.exitCode !== 0,
      `expected non-zero exit for --offset ${bad}`,
    );
    assert.match(result.stderr, /offset/i);
  }
});

test('argument validation: unknown flag', async () => {
  const dbPath = createSeededDb();
  const result = await captureRun([
    '--address',
    ADDRESS,
    '--db',
    dbPath,
    '--bogus',
  ]);

  assert.ok(result.exitCode !== undefined && result.exitCode !== 0);
  assert.match(result.stderr, /unknown|unrecognized|bogus/i);
});

test('--help prints usage and exits cleanly', async () => {
  const result = await captureRun(['--help']);

  assert.equal(result.error, undefined);
  assert.equal(result.exitCode, undefined);
  assert.match(result.stdout, /usage/i);
  assert.match(result.stdout, /--address/);
  assert.match(result.stdout, /--db/);
});

test('-h prints usage and exits cleanly', async () => {
  const result = await captureRun(['-h']);

  assert.equal(result.error, undefined);
  assert.equal(result.exitCode, undefined);
  assert.match(result.stdout, /usage/i);
});

test('database open failure path produces expected error message', async () => {
  const dir = makeTempDir();
  const badPath = path.join(dir, 'does-not-exist', 'nested', 'compliance.db');

  const result = await captureRun([
    '--address',
    ADDRESS,
    '--db',
    badPath,
  ]);

  assert.ok(
    result.exitCode !== undefined && result.exitCode !== 0,
    'expected non-zero exit when db cannot be opened',
  );
  assert.match(result.stderr, /database|db|open|failed/i);
});