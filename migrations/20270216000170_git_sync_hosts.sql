-- Git sync (ADR-116) also commits to Gitea, Forgejo, Bitbucket Cloud and
-- Azure DevOps.

ALTER TABLE git_connections DROP CONSTRAINT git_connections_provider_check;
ALTER TABLE git_connections ADD CONSTRAINT git_connections_provider_check
    CHECK (provider IN ('github', 'gitlab', 'gitea', 'forgejo', 'bitbucket', 'azure_devops'));
