-- Score de quem deve na divisão: vencimento da divisão. A parte ligada à
-- conta (`participant_user_id`, já existe desde a 0003) só começou a ser
-- preenchida pelo backend agora, resolvida pelo e-mail do participante.
-- Sem conta ligada, a parte continua nome livre e pagamento público, sem score.

ALTER TABLE expense_splits ADD COLUMN vence_em TIMESTAMPTZ;
UPDATE expense_splits SET vence_em = created_at + interval '7 days' WHERE vence_em IS NULL;
ALTER TABLE expense_splits ALTER COLUMN vence_em SET NOT NULL;

CREATE INDEX expense_split_parts_participant_idx
    ON expense_split_parts (participant_user_id) WHERE participant_user_id IS NOT NULL;
