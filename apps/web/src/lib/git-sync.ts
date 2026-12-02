/** The Git hosts Git sync commits to, and what to tell people about each. */

export type GitProvider = 'github' | 'gitlab' | 'gitea' | 'forgejo' | 'bitbucket' | 'azure_devops';

interface Host {
	label: string;
	/** The API address used when none is given. */
	api: string;
	/** Under the API address field. */
	apiHint: string;
	/** Under the repository field. */
	repository: string;
	/** What token to make, and what it needs. */
	token: string;
}

export const HOSTS: Record<GitProvider, Host> = {
	github: {
		label: 'GitHub',
		api: 'https://api.github.com',
		apiHint:
			'Leave empty for GitHub.com. GitHub Enterprise Server: https://github.example.com/api/v3',
		repository: 'owner/name',
		token:
			'A fine-grained token for just this repository, with Contents read and write (and Pull requests, if Huxley opens them).'
	},
	gitlab: {
		label: 'GitLab',
		api: 'https://gitlab.com',
		apiHint: 'Leave empty for GitLab.com, or your GitLab, such as https://gitlab.example.com',
		repository: 'The project path, such as group/project',
		token: 'A project access token with the api scope and the Developer role or above.'
	},
	gitea: {
		label: 'Gitea',
		api: 'https://gitea.com',
		apiHint:
			'Your Gitea (1.22 or later), such as https://gitea.example.com. Leave empty for gitea.com.',
		repository: 'owner/name',
		token: 'An access token with read and write access to repositories.'
	},
	forgejo: {
		label: 'Forgejo',
		api: 'https://codeberg.org',
		apiHint:
			'Your Forgejo (7 or later), such as https://forgejo.example.com. Leave empty for Codeberg.',
		repository: 'owner/name',
		token: 'An access token with read and write access to repositories.'
	},
	bitbucket: {
		label: 'Bitbucket',
		api: 'https://api.bitbucket.org',
		apiHint: 'Leave empty: Bitbucket Cloud.',
		repository: 'workspace/repository',
		token:
			'A repository access token with Repositories write and Pull requests write. An app password works too, as username:password.'
	},
	azure_devops: {
		label: 'Azure DevOps',
		api: 'https://dev.azure.com',
		apiHint:
			'Leave empty for Azure DevOps Services. Azure DevOps Server: its address, such as https://devops.example.com/tfs',
		repository: 'organization/project/repository (on Server, collection/project/repository)',
		token: 'A personal access token with Code read and write.'
	}
};

export const PROVIDER_OPTIONS = (Object.keys(HOSTS) as GitProvider[]).map((value) => ({
	value,
	label: HOSTS[value].label
}));

export function isProvider(value: string): value is GitProvider {
	return value in HOSTS;
}

/** The repository's web address, from its API address. */
export function repositoryUrl(provider: GitProvider, apiUrl: string, repository: string): string {
	const api = apiUrl.replace(/\/+$/, '');
	switch (provider) {
		case 'github': {
			const site =
				api === 'https://api.github.com' ? 'https://github.com' : api.replace(/\/api\/v3$/, '');
			return `${site}/${repository}`;
		}
		case 'bitbucket':
			return `${api.replace('://api.', '://')}/${repository}`;
		case 'azure_devops': {
			const [org, project, repo] = repository.split('/');
			return `${api}/${org}/${encodeURIComponent(project ?? '')}/_git/${encodeURIComponent(repo ?? '')}`;
		}
		default:
			return `${api}/${repository}`;
	}
}
