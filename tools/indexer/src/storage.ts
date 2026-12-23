import type { EventRecord, EventQuery, EventQueryResult } from './types';

export interface StorageConfig {
  backend?: 'sqlite' | 'postgres';
  sqlitePath?: string;
  postgresUrl?: string;
  postgresSchema?: string;
  postgresPoolSize?: number;
  postgresSsl?: boolean;
}

export interface Storage {
  /** Open the underlying connection/pool and run migrations. */
  open(): Promise<void>;
  /** Run pending schema migrations. */
  migrate(): Promise<void>;
  /** Apply a batch of events atomically, advancing the indexed ledger cursor. */
  applyEvents(events: EventRecord[], lastLedger: number): Promise<void>;
  /** Return the last indexed ledger sequence, or null if none. */
  getLastIndexedLedger(): Promise<number | null>;
  /** Persist the last indexed ledger sequence. */
  setLastIndexedLedger(ledger: number): Promise<void>;
  /** Query events by address and optional filters. */
  queryEventsByAddress(query: EventQuery): Promise<EventQueryResult>;
  /** Health check used by health.ts. */
  healthCheck(): Promise<{ ok: boolean; details?: string }>;
  /** Close the connection/pool. */
  close(): Promise<void>;
}

export type StorageFactory = (config: StorageConfig) => Storage;

export function createStorage(config: StorageConfig = {}): Storage {
  const backend = config.backend ?? (config.postgresUrl ? 'postgres' : 'sqlite');

  switch (backend) {
    case 'postgres': {
      if (!config.postgresUrl) {
        throw new Error('createStorage: postgres backend requires postgresUrl');
      }
      // Lazy require to avoid loading the postgres driver when using sqlite.
      // eslint-disable-next-line @typescript-eslint/no-var-requires
      const { PostgresStorage } = require('./storage-postgres');
      return new PostgresStorage({
        url: config.postgresUrl,
        schema: config.postgresSchema,
        poolSize: config.postgresPoolSize,
        ssl: config.postgresSsl,
      });
    }
    case 'sqlite': {
      // eslint-disable-next-line @typescript-eslint/no-var-requires
      const { SqliteStorage } = require('./storage-sqlite');
      return new SqliteStorage({
        path: config.sqlitePath,
      });
    }
    default:
      throw new Error(`createStorage: unsupported backend "${String(backend)}"`);
  }
}