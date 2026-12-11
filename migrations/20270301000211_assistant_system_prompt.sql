-- The system prompt a conversation was started with (sc-89). It is kept and
-- sent unchanged on every later turn: Anthropic binds a turn's thinking
-- blocks to the prompt they were written under, and rejects them (400)
-- when the prompt has changed, for example when an engine project's item
-- list grew after the person approved a draft. None: from before this; the
-- next turn saves the prompt it builds.
ALTER TABLE assistant_conversations ADD COLUMN system_prompt text;
