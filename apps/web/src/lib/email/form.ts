import type { components } from '@usehuxley/api-client';

type View = components['schemas']['EmailSettingsView'];

/** The email settings form's fields (never the password or secret). */
export type EmailFormValues = {
	transport: 'smtp' | 'graph';
	from: string;
	host: string;
	port: string;
	security: 'tls' | 'start_tls' | 'none';
	username: string;
	tenantId: string;
	clientId: string;
	graphUrl: string;
	loginUrl: string;
	testTo: string;
};

/** What an email settings action sends back to the form. */
export type EmailFormResult = {
	values: EmailFormValues;
	error?: string;
	saved?: boolean;
	/** The address a test message went to. */
	tested?: string;
};

/** The form's starting values: the saved settings, or SMTP on port 587. */
export function initialValues(view: View | null | undefined, testTo: string): EmailFormValues {
	return {
		transport: view?.transport ?? 'smtp',
		from: view?.from ?? '',
		host: view?.smtp?.host ?? '',
		port: String(view?.smtp?.port ?? 587),
		security: view?.smtp?.security ?? 'start_tls',
		username: view?.smtp?.username ?? '',
		tenantId: view?.graph?.tenantId ?? '',
		clientId: view?.graph?.clientId ?? '',
		graphUrl: view?.graph?.url ?? '',
		loginUrl: view?.graph?.loginUrl ?? '',
		testTo
	};
}

/** The port that usually goes with each kind of SMTP security. */
export const DEFAULT_PORTS: Record<EmailFormValues['security'], string> = {
	tls: '465',
	start_tls: '587',
	none: '25'
};
