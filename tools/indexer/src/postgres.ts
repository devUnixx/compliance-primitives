import { Pool, PoolClient, PoolConfig } from 'pg';
import type {
  Storage,
  IndexedEvent,
  AllowlistEntry,
  DenylistEntry,
  JurisdictionEntry,
  AuditLogEntry,
  MultisigSigner,
  AggregatorConfig,
  CircuitBreakerState,
  EventQueryFilters,
  EventQueryResult,
} from './storage';

const MIGRATIONS: { version: number; sql: string }[] = [
  {
    version: 1,
    sql: `
      CREATE TABLE IF NOT EXISTS events (
        id BIGSERIAL PRIMARY KEY,
        contract_id TEXT NOT NULL,
        ledger INTEGER NOT NULL,
        tx_hash TEXT NOT NULL,
        event_type TEXT NOT NULL,
        topics TEXT[] NOT NULL DEFAULT '{}',
        data TEXT NOT NULL,
        address TEXT,
        created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
        UNIQUE (contract_id, ledger, tx_hash, event_type)
      );
      CREATE INDEX IF NOT EXISTS idx_events_address ON events (address);
      CREATE INDEX IF NOT EXISTS idx_events_ledger ON events (ledger);
      CREATE INDEX IF NOT EXISTS idx_events_contract ON events (contract_id);
      CREATE INDEX IF NOT EXISTS idx_events_type ON events (event_type);

      CREATE TABLE IF NOT EXISTS allowlist (
        address TEXT PRIMARY KEY,
        reason TEXT,
        added_by TEXT,
        added_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
      );

      CREATE TABLE IF NOT EXISTS denylist (
        address TEXT PRIMARY KEY,
        reason TEXT,
        added_by TEXT,
        added_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
      );

      CREATE TABLE IF NOT EXISTS jurisdictions (
        id BIGSERIAL PRIMARY KEY,
        country_code TEXT NOT NULL UNIQUE,
        status TEXT NOT NULL,
        updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
      );

      CREATE TABLE IF NOT EXISTS audit_log (
        id BIGSERIAL PRIMARY KEY,
        actor TEXT NOT NULL,
        action TEXT NOT NULL,
        target TEXT,
        details TEXT,
        created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
      );
      CREATE INDEX IF NOT EXISTS idx_audit_log_created ON audit_log (created_at);

      CREATE TABLE IF NOT EXISTS multisig_signers (
        address TEXT PRIMARY KEY,
        added_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
      );

      CREATE TABLE IF NOT EXISTS multisig_threshold (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        threshold INTEGER NOT NULL,
        updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
      );

      CREATE TABLE IF NOT EXISTS aggregator_config (
        key TEXT PRIMARY KEY,
        value TEXT NOT NULL,
        updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
      );

      CREATE TABLE IF NOT EXISTS circuit_breaker_state (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        is_open BOOLEAN NOT NULL DEFAULT FALSE,
        reason TEXT,
        opened_at TIMESTAMPTZ,
        updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
      );

      CREATE TABLE IF NOT EXISTS indexer_state (
        key TEXT PRIMARY KEY,
        value TEXT NOT NULL,
        updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
      );
    `,
  },
];

export interface PostgresStorageOptions {
  connectionString?: string;
  poolConfig?: Partial<PoolConfig>;
}

export class PostgresStorage implements Storage {
  private pool: Pool;
  private closed = false;

  constructor(options: PostgresStorageOptions = {}) {
    const connectionString =
      options.connectionString ?? process.env.DATABASE_URL;
    if (!connectionString) {
      throw new Error(
        'PostgresStorage requires a connection string (DATABASE_URL)',
      );
    }

    const poolConfig: PoolConfig = {
      connectionString,
      max: Number(process.env.PG_POOL_MAX ?? 10),
      idleTimeoutMillis: Number(process.env.PG_IDLE_TIMEOUT_MS ?? 30000),
      connectionTimeoutMillis: Number(
        process.env.PG_CONNECTION_TIMEOUT_MS ?? 5000,
      ),
      ...options.poolConfig,
    };

    this.pool = new Pool(poolConfig);
  }

  async init(): Promise<void> {
    await this.migrate();
  }

  async migrate(): Promise<void> {
    const client = await this.pool.connect();
    try {
      await client.query('BEGIN');
      // Advisory lock to serialize migrations across instances.
      await client.query('SELECT pg_advisory_xact_lock($1)', [1003001]);

      await client.query(`
        CREATE TABLE IF NOT EXISTS schema_migrations (
          version INTEGER PRIMARY KEY,
          applied_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
        )
      `);

      const applied = await client.query<{ version: number }>(
        'SELECT version FROM schema_migrations',
      );
      const appliedVersions = new Set(applied.rows.map((r) => r.version));

      for (const migration of MIGRATIONS) {
        if (appliedVersions.has(migration.version)) continue;
        await client.query(migration.sql);
        await client.query(
          'INSERT INTO schema_migrations (version) VALUES ($1) ON CONFLICT (version) DO NOTHING',
          [migration.version],
        );
      }

      await client.query('COMMIT');
    } catch (err) {
      await client.query('ROLLBACK');
      throw err;
    } finally {
      client.release();
    }
  }

  private async withTransaction<T>(
    fn: (client: PoolClient) => Promise<T>,
  ): Promise<T> {
    const client = await this.pool.connect();
    try {
      await client.query('BEGIN');
      const result = await fn(client);
      await client.query('COMMIT');
      return result;
    } catch (err) {
      await client.query('ROLLBACK');
      throw err;
    } finally {
      client.release();
    }
  }

  async applyEvents(events: IndexedEvent[]): Promise<void> {
    if (events.length === 0) return;

    await this.withTransaction(async (client) => {
      for (const event of events) {
        await client.query(
          `INSERT INTO events (contract_id, ledger, tx_hash, event_type, topics, data, address)
           VALUES ($1, $2, $3, $4, $5, $6, $7)
           ON CONFLICT (contract_id, ledger, tx_hash, event_type) DO NOTHING`,
          [
            event.contractId,
            event.ledger,
            event.txHash,
            event.eventType,
            event.topics ?? [],
            event.data,
            event.address ?? null,
          ],
        );
      }
    });
  }

  async getLastIndexedLedger(): Promise<number | null> {
    const result = await this.pool.query<{ value: string }>(
      `SELECT value FROM indexer_state WHERE key = 'last_indexed_ledger'`,
    );
    if (result.rows.length === 0) return null;
    const parsed = Number(result.rows[0].value);
    return Number.isFinite(parsed) ? parsed : null;
  }

  async setLastIndexedLedger(ledger: number): Promise<void> {
    await this.pool.query(
      `INSERT INTO indexer_state (key, value, updated_at)
       VALUES ('last_indexed_ledger', $1, NOW())
       ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value, updated_at = NOW()`,
      [String(ledger)],
    );
  }

  async queryEventsByAddress(
    address: string,
    filters: EventQueryFilters = {},
  ): Promise<EventQueryResult> {
    const conditions: string[] = ['address = $1'];
    const params: unknown[] = [address];
    let paramIndex = 2;

    if (filters.contractId) {
      conditions.push(`contract_id = $${paramIndex++}`);
      params.push(filters.contractId);
    }
    if (filters.eventType) {
      conditions.push(`event_type = $${paramIndex++}`);
      params.push(filters.eventType);
    }
    if (filters.fromLedger !== undefined) {
      conditions.push(`ledger >= $${paramIndex++}`);
      params.push(filters.fromLedger);
    }
    if (filters.toLedger !== undefined) {
      conditions.push(`ledger <= $${paramIndex++}`);
      params.push(filters.toLedger);
    }

    const whereClause = conditions.join(' AND ');
    const limit = filters.limit ?? 100;
    const offset = filters.offset ?? 0;

    const countResult = await this.pool.query<{ count: string }>(
      `SELECT COUNT(*)::text AS count FROM events WHERE ${whereClause}`,
      params,
    );
    const total = Number(countResult.rows[0]?.count ?? 0);

    const rowsResult = await this.pool.query(
      `SELECT id, contract_id, ledger, tx_hash, event_type, topics, data, address, created_at
       FROM events
       WHERE ${whereClause}
       ORDER BY ledger DESC, id DESC
       LIMIT $${paramIndex++} OFFSET $${paramIndex++}`,
      [...params, limit, offset],
    );

    const events: IndexedEvent[] = rowsResult.rows.map((row) => ({
      id: Number(row.id),
      contractId: row.contract_id,
      ledger: Number(row.ledger),
      txHash: row.tx_hash,
      eventType: row.event_type,
      topics: row.topics ?? [],
      data: row.data,
      address: row.address ?? undefined,
      createdAt:
        row.created_at instanceof Date
          ? row.created_at.toISOString()
          : String(row.created_at),
    }));

    return { events, total, limit, offset };
  }

  // ---- Allowlist ----

  async addAllowlistEntry(entry: AllowlistEntry): Promise<void> {
    await this.pool.query(
      `INSERT INTO allowlist (address, reason, added_by, added_at)
       VALUES ($1, $2, $3, COALESCE($4, NOW()))
       ON CONFLICT (address) DO UPDATE
       SET reason = EXCLUDED.reason,
           added_by = EXCLUDED.added_by,
           added_at = EXCLUDED.added_at`,
      [
        entry.address,
        entry.reason ?? null,
        entry.addedBy ?? null,
        entry.addedAt ?? null,
      ],
    );
  }

  async removeAllowlistEntry(address: string): Promise<void> {
    await this.pool.query('DELETE FROM allowlist WHERE address = $1', [
      address,
    ]);
  }

  async getAllowlist(): Promise<AllowlistEntry[]> {
    const result = await this.pool.query(
      'SELECT address, reason, added_by, added_at FROM allowlist ORDER BY added_at DESC',
    );
    return result.rows.map((row) => ({
      address: row.address,
      reason: row.reason ?? undefined,
      addedBy: row.added_by ?? undefined,
      addedAt:
        row.added_at instanceof Date
          ? row.added_at.toISOString()
          : String(row.added_at),
    }));
  }

  // ---- Denylist ----

  async addDenylistEntry(entry: DenylistEntry): Promise<void> {
    await this.pool.query(
      `INSERT INTO denylist (address, reason, added_by, added_at)
       VALUES ($1, $2, $3, COALESCE($4, NOW()))
       ON CONFLICT (address) DO UPDATE
       SET reason = EXCLUDED.reason,
           added_by = EXCLUDED.added_by,
           added_at = EXCLUDED.added_at`,
      [
        entry.address,
        entry.reason ?? null,
        entry.addedBy ?? null,
        entry.addedAt ?? null,
      ],
    );
  }

  async removeDenylistEntry(address: string): Promise<void> {
    await this.pool.query('DELETE FROM denylist WHERE address = $1', [address]);
  }

  async getDenylist(): Promise<DenylistEntry[]> {
    const result = await this.pool.query(
      'SELECT address, reason, added_by, added_at FROM denylist ORDER BY added_at DESC',
    );
    return result.rows.map((row) => ({
      address: row.address,
      reason: row.reason ?? undefined,
      addedBy: row.added_by ?? undefined,
      addedAt:
        row.added_at instanceof Date
          ? row.added_at.toISOString()
          : String(row.added_at),
    }));
  }

  // ---- Jurisdictions ----

  async upsertJurisdiction(entry: JurisdictionEntry): Promise<void> {
    await this.pool.query(
      `INSERT INTO jurisdictions (country_code, status, updated_at)
       VALUES ($1, $2, COALESCE($3, NOW()))
       ON CONFLICT (country_code) DO UPDATE
       SET status = EXCLUDED.status,
           updated_at = EXCLUDED.updated_at`,
      [entry.countryCode, entry.status, entry.updatedAt ?? null],
    );
  }

  async deleteJurisdiction(countryCode: string): Promise<void> {
    await this.pool.query(
      'DELETE FROM jurisdictions WHERE country_code = $1',
      [countryCode],
    );
  }

  async getJurisdictions(): Promise<JurisdictionEntry[]> {
    const result = await this.pool.query(
      'SELECT country_code, status, updated_at FROM jurisdictions ORDER BY country_code ASC',
    );
    return result.rows.map((row) => ({
      countryCode: row.country_code,
      status: row.status,
      updatedAt:
        row.updated_at instanceof Date
          ? row.updated_at.toISOString()
          : String(row.updated_at),
    }));
  }

  // ---- Audit log ----

  async appendAuditLog(entry: AuditLogEntry): Promise<void> {
    await this.pool.query(
      `INSERT INTO audit_log (actor, action, target, details, created_at)
       VALUES ($1, $2, $3, $4, COALESCE($5, NOW()))`,
      [
        entry.actor,
        entry.action,
        entry.target ?? null,
        entry.details ?? null,
        entry.createdAt ?? null,
      ],
    );
  }

  async getAuditLog(limit = 100, offset = 0): Promise<AuditLogEntry[]> {
    const result = await this.pool.query(
      `SELECT id, actor, action, target, details, created_at
       FROM audit_log
       ORDER BY created_at DESC, id DESC
       LIMIT $1 OFFSET $2`,
      [limit, offset],
    );
    return result.rows.map((row) => ({
      id: Number(row.id),
      actor: row.actor,
      action: row.action,
      target: row.target ?? undefined,
      details: row.details ?? undefined,
      createdAt:
        row.created_at instanceof Date
          ? row.created_at.toISOString()
          : String(row.created_at),
    }));
  }

  // ---- Multisig ----

  async addMultisigSigner(signer: MultisigSigner): Promise<void> {
    await this.pool.query(
      `INSERT INTO multisig_signers (address, added_at)
       VALUES ($1, COALESCE($2, NOW()))
       ON CONFLICT (address) DO NOTHING`,
      [signer.address, signer.addedAt ?? null],
    );
  }

  async removeMultisigSigner(address: string): Promise<void> {
    await this.pool.query(
      'DELETE FROM multisig_signers WHERE address = $1',
      [address],
    );
  }

  async getMultisigSigners(): Promise<MultisigSigner[]> {
    const result = await this.pool.query(
      'SELECT address, added_at FROM multisig_signers ORDER BY added_at ASC',
    );
    return result.rows.map((row) => ({
      address: row.address,
      addedAt:
        row.added_at instanceof Date
          ? row.added_at.toISOString()
          : String(row.added_at),
    }));
  }

  async setMultisigThreshold(threshold: number): Promise<void> {
    await this.pool.query(
      `INSERT INTO multisig_threshold (id, threshold, updated_at)
       VALUES (1, $1, NOW())
       ON CONFLICT (id) DO UPDATE
       SET threshold = EXCLUDED.threshold, updated_at = NOW()`,
      [threshold],
    );
  }

  async getMultisigThreshold(): Promise<number | null> {
    const result = await this.pool.query<{ threshold: number }>(
      'SELECT threshold FROM multisig_threshold WHERE id = 1',
    );
    if (result.rows.length === 0) return null;
    return Number(result.rows[0].threshold);
  }

  // ---- Aggregator config ----

  async setAggregatorConfig(key: string, value: string): Promise<void> {
    await this.pool.query(
      `INSERT INTO aggregator_config (key, value, updated_at)
       VALUES ($1, $2, NOW())
       ON CONFLICT (key) DO UPDATE
       SET value = EXCLUDED.value, updated_at = NOW()`,
      [key, value],
    );
  }

  async getAggregatorConfig(key: string): Promise<string | null> {
    const result = await this.pool.query<{ value: string }>(
      'SELECT value FROM aggregator_config WHERE key = $1',
      [key],
    );
    if (result.rows.length === 0) return null;
    return result.rows[0].value;
  }

  async deleteAggregatorConfig(key: string): Promise<void> {
    await this.pool.query('DELETE FROM aggregator_config WHERE key = $1', [key]);
  }

  // ---- Circuit breaker ----

  async setCircuitBreakerState(state: CircuitBreakerState): Promise<void> {
    await this.pool.query(
      `INSERT INTO circuit_breaker_state (id, is_open, reason, opened_at, updated_at)
       VALUES (1, $1, $2, $3, NOW())
       ON CONFLICT (id) DO UPDATE
       SET is_open = EXCLUDED.is_open,
           reason = EXCLUDED.reason,
           opened_at = EXCLUDED.opened_at,
           updated_at = NOW()`,
      [
        Boolean(state.isOpen),
        state.reason ?? null,
        state.openedAt ?? null,
      ],
    );
  }

  async getCircuitBreakerState(): Promise<CircuitBreakerState | null> {
    const result = await this.pool.query(
      'SELECT is_open, reason, opened_at, updated_at FROM circuit_breaker_state WHERE id = 1',
    );
    if (result.rows.length === 0) return null;
    const row = result.rows[0];
    return {
      isOpen: Boolean(row.is_open),
      reason: row.reason ?? undefined,
      openedAt:
        row.opened_at instanceof Date
          ? row.opened_at.toISOString()
          : row.opened_at
            ? String(row.opened_at)
            : undefined,
      updatedAt:
        row.updated_at instanceof Date
          ? row.updated_at.toISOString()
          : String(row.updated_at),
    };
  }

  async close(): Promise<void> {
    if (this.closed) return;
    this.closed = true;
    await this.pool.end();
  }
}

export function createPostgresStorage(
  options?: PostgresStorageOptions,
): PostgresStorage {
  return new PostgresStorage(options);
}