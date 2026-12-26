export type LogLevel = 'info' | 'warn' | 'error';

export type LogFormat = 'text' | 'json';

export type LogContext = Record<string, unknown>;

export interface Logger {
  info(message: string, context?: LogContext): void;
  warn(message: string, context?: LogContext): void;
  error(message: string, context?: LogContext): void;
}

export interface LoggerOptions {
  format?: LogFormat;
  /** Optional sink overrides, primarily for testing. */
  stdout?: (line: string) => void;
  stderr?: (line: string) => void;
  /** Optional clock override, primarily for testing. */
  now?: () => Date;
}

function serializeError(err: unknown): unknown {
  if (err instanceof Error) {
    const out: Record<string, unknown> = {
      name: err.name,
      message: err.message,
    };
    if (err.stack) {
      out.stack = err.stack;
    }
    const cause = (err as { cause?: unknown }).cause;
    if (cause !== undefined) {
      out.cause = serializeError(cause);
    }
    return out;
  }
  if (typeof err === 'object' && err !== null) {
    const out: Record<string, unknown> = {};
    for (const [key, value] of Object.entries(err as Record<string, unknown>)) {
      out[key] = value instanceof Error ? serializeError(value) : value;
    }
    return out;
  }
  return err;
}

function normalizeContext(context?: LogContext): LogContext | undefined {
  if (!context) return undefined;
  const out: LogContext = {};
  for (const [key, value] of Object.entries(context)) {
    out[key] = value instanceof Error ? serializeError(value) : value;
  }
  return out;
}

function formatTextValue(value: unknown): string {
  if (value instanceof Error) {
    return value.stack ?? `${value.name}: ${value.message}`;
  }
  if (typeof value === 'string') return value;
  try {
    return JSON.stringify(value);
  } catch {
    return String(value);
  }
}

function formatTextLine(
  level: LogLevel,
  message: string,
  context?: LogContext,
): string {
  const prefix = `[${level.toUpperCase()}]`;
  const base = `${prefix} ${message}`;
  if (!context) return base;
  const entries = Object.entries(context);
  if (entries.length === 0) return base;
  const parts = entries.map(([key, value]) => `${key}=${formatTextValue(value)}`);
  return `${base} ${parts.join(' ')}`;
}

function formatJsonLine(
  level: LogLevel,
  message: string,
  timestamp: string,
  context?: LogContext,
): string {
  const record: Record<string, unknown> = {
    timestamp,
    level,
    message,
  };
  if (context) {
    for (const [key, value] of Object.entries(context)) {
      // Reserved fields are owned by the logger; keep them authoritative.
      if (key === 'timestamp' || key === 'level' || key === 'message') continue;
      record[key] = value;
    }
  }
  try {
    return JSON.stringify(record);
  } catch {
    // Fall back to a minimal record if context contains circular references.
    return JSON.stringify({
      timestamp,
      level,
      message,
      context: '[unserializable]',
    });
  }
}

export function createLogger(options: LoggerOptions = {}): Logger {
  const format: LogFormat = options.format ?? 'text';
  const writeOut = options.stdout ?? ((line: string) => process.stdout.write(`${line}\n`));
  const writeErr = options.stderr ?? ((line: string) => process.stderr.write(`${line}\n`));
  const now = options.now ?? (() => new Date());

  const emit = (level: LogLevel, message: string, context?: LogContext): void => {
    const normalized = normalizeContext(context);
    const line =
      format === 'json'
        ? formatJsonLine(level, message, now().toISOString(), normalized)
        : formatTextLine(level, message, normalized);
    if (level === 'error') {
      writeErr(line);
    } else {
      writeOut(line);
    }
  };

  return {
    info: (message, context) => emit('info', message, context),
    warn: (message, context) => emit('warn', message, context),
    error: (message, context) => emit('error', message, context),
  };
}

export function resolveLogFormat(value?: string): LogFormat {
  const normalized = (value ?? '').trim().toLowerCase();
  return normalized === 'json' ? 'json' : 'text';
}

let defaultLogger: Logger | undefined;

export function getLogger(options?: LoggerOptions): Logger {
  if (!defaultLogger) {
    defaultLogger = createLogger({
      format: resolveLogFormat(process.env.INDEXER_LOG_FORMAT),
      ...options,
    });
  }
  return defaultLogger;
}

export function setLogger(logger: Logger): void {
  defaultLogger = logger;
}

export default getLogger;