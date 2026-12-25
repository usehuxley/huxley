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
	},
	{
		value: 'mongodb',
		label: 'MongoDB',
		port: 27017,
		placeholder: '',
		hint: 'Also Atlas, Amazon DocumentDB, Azure Cosmos DB for MongoDB'
	},
	{
		value: 'cosmos',
		label: 'Azure Cosmos DB',
		port: 443,
		placeholder: '',
		hint: 'Cosmos DB for NoSQL, by its account key or an Entra app'
	},
	{
		value: 'dynamodb',
		label: 'Amazon DynamoDB',
		port: 443,
		placeholder: '',
		hint: 'By an IAM access key'
	},
	{
		value: 'azure_tables',
		label: 'Azure Table Storage',
		port: 443,
		placeholder: '',
		hint: 'Also Cosmos DB for Table; by the account key, a SAS token or an Entra app'
	}
] as const;

/** Which steps use a database: `sql.*`, `redis.command` or `nosql.*`. */
export type DatabaseFamily = 'sql' | 'redis' | 'nosql';

/** Engines reached over HTTP (cloud document and key-value stores). */
export const CLOUD_STORES: readonly string[] = ['cosmos', 'dynamodb', 'azure_tables'];

export function familyOf(engine: string): DatabaseFamily {
	if (engine === 'redis') return 'redis';
	return engine === 'mongodb' || CLOUD_STORES.includes(engine) ? 'nosql' : 'sql';
}

/** How a cloud store's connection signs in, by engine. */
export function credentialsFor(engine: string): { value: string; label: string }[] {
	switch (engine) {
		case 'cosmos':
			return [
				{ value: 'key', label: 'Account Key' },
				{ value: 'entra', label: 'Microsoft Entra App' }
			];
		case 'azure_tables':
			return [
				{ value: 'key', label: 'Account Key' },
				{ value: 'sas', label: 'SAS Token' },
				{ value: 'entra', label: 'Microsoft Entra App' }
			];
		case 'dynamodb':
			return [{ value: 'key', label: 'IAM Access Key' }];
		default:
			return [];
	}
}

/** What a connection's user name and password are, for its fields. */
export function loginLabels(
	engine: string,
	auth: string
): { username: string; usernameHint: string; password: string } {
	if (auth === 'entra') {
		return {
			username: 'Client ID',
			usernameHint: "The Entra app's application (client) ID",
			password: 'Client Secret'
		};
	}
	switch (engine) {
		case 'dynamodb':
			return { username: 'Access Key ID', usernameHint: '', password: 'Secret Access Key' };
		case 'cosmos':
			return {
				username: 'Account Name',
				usernameHint: "Optional; the host's account by default",
				password: 'Account Key'
			};
		case 'azure_tables':
			return {
				username: 'Account Name',
				usernameHint: "Optional; the host's account by default",
				password: auth === 'sas' ? 'SAS Token' : 'Account Key'
			};
		default:
			return { username: 'User Name', usernameHint: '', password: 'Password' };
	}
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
