import { describe, expect, it } from 'vitest';
import { HOSTS, isProvider, repositoryUrl } from './git-sync.ts';

describe('repositoryUrl', () => {
	it('links each host’s repository page', () => {
		expect(repositoryUrl('github', 'https://api.github.com', 'acme/ops')).toBe(
			'https://github.com/acme/ops'
		);
		expect(repositoryUrl('github', 'https://ghe.example/api/v3/', 'acme/ops')).toBe(
			'https://ghe.example/acme/ops'
		);
		expect(repositoryUrl('gitlab', 'https://gitlab.com', 'group/sub/ops')).toBe(
			'https://gitlab.com/group/sub/ops'
		);
		expect(repositoryUrl('forgejo', 'https://codeberg.org', 'acme/ops')).toBe(
			'https://codeberg.org/acme/ops'
		);
		expect(repositoryUrl('bitbucket', 'https://api.bitbucket.org', 'acme/ops')).toBe(
			'https://bitbucket.org/acme/ops'
		);
		expect(repositoryUrl('azure_devops', 'https://dev.azure.com', 'acme/Ops Team/ops')).toBe(
			'https://dev.azure.com/acme/Ops%20Team/_git/ops'
		);
	});

	it('knows every provider the server does', () => {
		expect(Object.keys(HOSTS).sort()).toEqual(
			['azure_devops', 'bitbucket', 'forgejo', 'gitea', 'github', 'gitlab'].sort()
		);
		expect(isProvider('gitea')).toBe(true);
		expect(isProvider('svn')).toBe(false);
	});
});
