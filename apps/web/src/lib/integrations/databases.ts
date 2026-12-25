/** External databases (ADR-143): engines, TLS modes and how they read. */

export const DATABASE_ENGINES = [
	{
		value: 'postgres',
		label: 'PostgreSQL',
		port: 5432,
		placeholder: '$1',
		hint: 'Also Amazon RDS and Aurora PostgreSQL, Azure, Supabase, Neon'
	},
	{
		value: 'mysql',
		label: 'MySQL / MariaDB',
		port: 3306,
		placeholder: '?',
		hint: 'Also Amazon RDS and Aurora MySQL, Azure'
	},
	{
		value: 'mssql',
		label: 'SQL Server',
		port: 1433,
		placeholder: '@P1',
		hint: 'Also Azure SQL and Amazon RDS for SQL Server (SQL logins)'
	},
	{
		value: 'redis',
		label: 'Redis / Valkey',
		port: 6379,
		placeholder: '',
		hint: 'Also Amazon ElastiCache and MemoryDB, Azure Cache for Redis'
	}
] as const;

/** Which steps use a database: `sql.*` or `redis.command`. */
export type DatabaseFamily = 'sql' | 'redis';

export function familyOf(engine: string): DatabaseFamily {
	return engine === 'redis' ? 'redis' : 'sql';
}

export type DatabaseEngine = (typeof DATABASE_ENGINES)[number]['value'];

export const TLS_MODES = [
	{ value: 'verify', label: 'Verify (encrypted, certificate checked)' },
	{ value: 'require', label: 'Require (encrypted, not checked)' },
	{ value: 'disable', label: 'Disable (not encrypted)' }
];

export function engineLabel(engine: string): string {
	return DATABASE_ENGINES.find((e) => e.value === engine)?.label ?? engine;
}

/** The engine's parameter placeholders, for hints: `$1, $2`. */
export function placeholders(engine: string | undefined): string {
	switch (engine) {
		case 'mysql':
			return '?, ?';
		case 'mssql':
			return '@P1, @P2';
		default:
			return '$1, $2';
	}
}
