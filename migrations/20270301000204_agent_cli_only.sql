-- Approvals that must come from the CLI (`huxley agent approve`, design
-- §6.10.3.9): what the next policy draft proposes. The root signs it, and
-- devices tell CLI approvals apart by their `huxley-cli:` origin.
ALTER TABLE agent_policy_rules
    ADD COLUMN cli_only_scripts uuid[] NOT NULL DEFAULT '{}' CHECK (cardinality(cli_only_scripts) <= 1000),
    ADD COLUMN cli_only_adhoc boolean NOT NULL DEFAULT false;
