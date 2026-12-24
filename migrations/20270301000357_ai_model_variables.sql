-- A variable type for AI model choices (ADR-140): { integration,
-- connection, model }. The `ai_model` variable is the default for AI steps.
ALTER TYPE variable_type ADD VALUE IF NOT EXISTS 'ai_model';
