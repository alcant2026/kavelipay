//! Divisão de despesa: uma pessoa paga, N participants devem partes.
//!
//! Duas garantias:
//!  1. A soma das partes é o total — verificado por constraint trigger no banco.
//!  2. Quitar uma parte devolve dinheiro ao dono da wallet via `Settlement`,
//!     que é a inversão contábil de `BillPaid`.
//!
//! Cada parte em aberto ganha um link público (`/cobranca/parte/{token}/pagar`)
//! que o participante abre sem conta: ele paga no Checkout Pro e quem confirma
//! é o webhook do Mercado Pago, não a palavra do dono. O clique manual em
//! `settle_part` continua existindo para quem pagou por fora (Pix direto).

use std::collections::HashMap;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Html;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::{AppError, AppResult};
use crate::ledger::{self, TransactionType};
use crate::money::Money;
use crate::routes::charges;
use crate::state::wallet_ativa;
use crate::state::AppState;

#[derive(Deserialize)]
pub struct NewSplit {
    pub description: String,
    /// Total pago pelo dono da wallet. Precisa bater com a soma das partes.
    pub total_amount: Money,
    pub parts: Vec<NewPart>,
    /// Classificação da despesa (opcional).
    pub category_id: Option<Uuid>,
    /// Prazo para quitar, em dias (1..=365). Omitido = 7. É o vencimento que
    /// o score do participante usa: sem ele, "não pagou" não tem régua.
    #[serde(default)]
    pub due_in_days: Option<i64>,
}

#[derive(Deserialize)]
pub struct NewPart {
    pub name: String,
    /// Valor que ESTE participante deve. A soma tem de fechar com o total.
    pub amount: Money,
    /// E-mail da conta KaveliPay do participante (opcional). Com conta
    /// existente, a parte é ligada ao usuário e entra no score dele;
    /// sem conta, a divisão segue só com o nome (link público, sem score).
    #[serde(default)]
    pub email: Option<String>,
}

#[derive(Serialize)]
pub struct SplitPartResponse {
    pub id: Uuid,
    pub name: String,
    pub owed_amount: Money,
    pub is_settled: bool,
    pub settled_at: Option<chrono::DateTime<chrono::Utc>>,
    /// Link https para o participante pagar sem ter o app. `None` quando já
    /// quitada — link aberto de parte paga só mostra "pagamento confirmado".
    pub link: Option<String>,
    /// Usuário KaveliPay ligado à parte (pelo e-mail informado). `None`
    /// quando o participante não tem conta — nome livre, sem score.
    pub participant_user_id: Option<Uuid>,
    /// Score atual do participante ligado, para o dono ver antes de dividir
    /// de novo. Mesmo número que o participante vê na home dele.
    pub participant_score: Option<i32>,
}

#[derive(Serialize)]
pub struct SplitResponse {
    pub id: Uuid,
    pub description: String,
    pub total_amount: Money,
    pub currency: String,
    /// Vencimento das partes (criação + prazo). Depois disto, parte aberta
    /// derruba o score do participante ligado.
    pub vence_em: chrono::DateTime<chrono::Utc>,
    pub parts: Vec<SplitPartResponse>,
    /// Soma das partes não quitadas — o que ainda precisa voltar.
    pub pending_amount: Money,
    pub balance: Money,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

/// POST /splits
///
/// Cria a divisão e debita o total da carteira numa transação só. As partes
/// entram na mesma transação SQL porque o trigger que valida a soma roda no
/// COMMIT — separá-las deixaria um estado intermediário inconsistente.
pub async fn create_split(
    State(state): State<AppState>,
    auth: crate::auth::AuthUser,
    Json(req): Json<NewSplit>,
) -> AppResult<(StatusCode, Json<SplitResponse>)> {
    let description = req.description.trim();
    if description.is_empty() {
        return Err(AppError::Validation("descrição é obrigatória".into()));
    }
    if !req.total_amount.is_positive() {
        return Err(AppError::Validation("total deve ser maior que zero".into()));
    }
    if req.parts.is_empty() {
        return Err(AppError::Validation(
            "divisão precisa de ao menos um participante".into(),
        ));
    }
    if req.parts.len() > 100 {
        return Err(AppError::Validation("máximo de 100 participantes".into()));
    }

    // Validação no Rust ANTES de tocar o banco: o trigger daria o mesmo erro,
    // mas como 500 de check_violation, não como 422 com mensagem útil.
    let mut soma = Decimal::ZERO;
    for p in &req.parts {
        if p.name.trim().is_empty() {
            return Err(AppError::Validation("participante sem nome".into()));
        }
        if !p.amount.is_positive() {
            return Err(AppError::Validation(
                "cada parte deve ser maior que zero".into(),
            ));
        }
        soma += p.amount.amount();
    }

    if soma != req.total_amount.amount() {
        return Err(AppError::Validation(format!(
            "a soma das partes ({soma}) não bate com o total ({})",
            req.total_amount.amount()
        )));
    }

    let due_in_days = req.due_in_days.unwrap_or(7);
    if !(1..=365).contains(&due_in_days) {
        return Err(AppError::Validation("prazo deve ser entre 1 e 365 dias".into()));
    }
    let vence_em = chrono::Utc::now() + chrono::Duration::days(due_in_days);

    // E-mail informado tem de ser conta existente: ligar a parte à pessoa
    // errada por grafia parecida puniria/ganharia o score de outro usuário.
    // Sem e-mail, a parte segue nome livre (link público, sem score).
    let mut participantes: Vec<Option<Uuid>> = Vec::with_capacity(req.parts.len());
    for p in &req.parts {
        match p.email.as_deref().map(str::trim).filter(|e| !e.is_empty()) {
            None => participantes.push(None),
            Some(email) => {
                let id = sqlx::query_scalar::<_, Uuid>(
                    "SELECT id FROM users WHERE lower(email) = lower($1)",
                )
                .bind(email)
                .fetch_optional(&state.db)
                .await?;
                let Some(id) = id else {
                    return Err(AppError::Validation(format!(
                        "participante com o e-mail {email} ainda não tem conta KaveliPay — peça o cadastro dele ou crie a divisão sem o e-mail"
                    )));
                };
                if id == auth.user_id() {
                    return Err(AppError::Validation(
                        "você não pode ser participante da própria divisão".into(),
                    ));
                }
                participantes.push(Some(id));
            }
        }
    }

    let wallet = wallet_ativa(&state, auth.user_id()).await?;

    let mut tx = state.db.begin().await?;

    // O dono paga a despesa inteira agora; as partes são a quem cabe cada
    // fatia do reembolso. `postar_em` roda dentro desta transação para que
    // a despesa e as partes entrem no MESMO commit — se as partes não
    // fecharem, o trigger recusa o commit e a despesa não fica órfã.
    let transaction_id = ledger::postar_em_com_categoria(
        &mut tx,
        wallet,
        TransactionType::Expense,
        req.total_amount,
        Some(description),
        Some(serde_json::json!({ "split": true })),
        req.category_id,
        Some(auth.user_id()),
    )
    .await?;

    let split_id = sqlx::query_scalar::<_, Uuid>(
        "INSERT INTO expense_splits
             (wallet_id, description, total_amount, ledger_transaction_id, vence_em)
         SELECT w.id, $2, $3, $4, $5 FROM wallets w WHERE w.id = $1
         RETURNING id",
    )
    .bind(wallet)
    .bind(description)
    .bind(req.total_amount.amount())
    .bind(transaction_id)
    .bind(vence_em)
    .fetch_one(&mut *tx)
    .await?;

    for (p, participante) in req.parts.iter().zip(participantes) {
        sqlx::query(
            "INSERT INTO expense_split_parts (split_id, participant_name, owed_amount, participant_user_id)
             VALUES ($1, $2, $3, $4)",
        )
        .bind(split_id)
        .bind(p.name.trim())
        .bind(p.amount.amount())
        .bind(participante)
        .execute(&mut *tx)
        .await?;
    }

    // O COMMIT dispara os triggers deferrados: se algo não fechar, a
    // transação inteira volta e nada é gravado.
    tx.commit().await?;

    buscar(&state, split_id, wallet).await.map(|s| (StatusCode::CREATED, Json(s)))
}

/// POST /splits/{id}/parts/{part_id}/settle
///
/// Registra que a parte foi quitada e devolve o dinheiro ao dono da wallet.
/// Idempotente: a parte já quitada é 409 e não move dinheiro duas vezes.
pub async fn settle_part(
    State(state): State<AppState>,
    auth: crate::auth::AuthUser,
    Path((split_id, part_id)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<SplitResponse>> {
    let wallet = wallet_ativa(&state, auth.user_id()).await?;

    let mut tx = state.db.begin().await?;

    // Filtra por split_id E wallet_id: um part_id de outra divisão (ou de
    // outro usuário) simplesmente não existe para quem pergunta. FOR UPDATE
    // serializa duas quitações concorrentes.
    let parte = sqlx::query_as::<_, (Decimal, String, bool)>(
        "SELECT p.owed_amount, p.participant_name, p.settled_at IS NOT NULL
           FROM expense_split_parts p
           JOIN expense_splits s ON s.id = p.split_id
          WHERE p.id = $1 AND p.split_id = $2 AND s.wallet_id = $3
          FOR UPDATE OF p",
    )
    .bind(part_id)
    .bind(split_id)
    .bind(wallet)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(AppError::NotFound("participante"))?;

    if parte.2 {
        return Err(AppError::Conflict("parte já quitada".into()));
    }

    // Transação primeiro: se o ledger recusar, a parte continua pendente —
    // e qualquer falha depois daqui desfaz os dois lados juntos.
    if let Err(e) = quitar_parte(&mut tx, wallet, split_id, part_id, &parte.1, parte.0, auth.user_id(), None).await
    {
        tx.rollback().await?;
        return Err(e);
    }

    tx.commit().await?;

    buscar(&state, split_id, wallet).await.map(Json)
}

/// GET /splits
pub async fn list_splits(
    State(state): State<AppState>,
    auth: crate::auth::AuthUser,
) -> AppResult<Json<Vec<SplitResponse>>> {
    let wallet = wallet_ativa(&state, auth.user_id()).await?;

    let splits = sqlx::query_as::<
        _,
        (
            Uuid,
            String,
            Decimal,
            String,
            chrono::DateTime<chrono::Utc>,
            chrono::DateTime<chrono::Utc>,
        ),
    >(
        "SELECT id, description, total_amount, currency, created_at, vence_em
           FROM expense_splits WHERE wallet_id = $1
          ORDER BY created_at DESC",
    )
    .bind(wallet)
    .fetch_all(&state.db)
    .await?;

    let (saldo, _) = ledger::saldo(&state.db, wallet).await?;
    let mut out = Vec::with_capacity(splits.len());
    let mut scores: HashMap<Uuid, i32> = HashMap::new();

    for (id, desc, total, currency, created_at, vence_em) in splits {
        let parts = sqlx::query_as::<
            _,
            (
                Uuid,
                String,
                Decimal,
                bool,
                Option<chrono::DateTime<chrono::Utc>>,
                String,
                Option<Uuid>,
            ),
        >(
            "SELECT id, participant_name, owed_amount, settled_at IS NOT NULL, settled_at, share_token, participant_user_id
               FROM expense_split_parts WHERE split_id = $1 ORDER BY created_at",
        )
        .bind(id)
        .fetch_all(&state.db)
        .await?;

        let pendente: Decimal = parts
            .iter()
            .filter(|p| !p.3)
            .map(|p| p.2)
            .sum();

        // Score do participante ligado, para o dono ver a ficha de quem deve.
        // Cache por requisição: o mesmo participante em N divisões consulta 1x.
        for p in &parts {
            if let Some(uid) = p.6 {
                if !scores.contains_key(&uid) {
                    let (score, _) =
                        crate::routes::caixinhas::score_do_dono(&state.db, uid).await?;
                    scores.insert(uid, score);
                }
            }
        }

        out.push(SplitResponse {
            id,
            description: desc,
            total_amount: Money::new(total),
            currency,
            vence_em,
            parts: parts
                .into_iter()
                .map(|(pid, name, owed, settled, at, token, participante)| SplitPartResponse {
                    id: pid,
                    name,
                    owed_amount: Money::new(owed),
                    is_settled: settled,
                    settled_at: at,
                    link: link_da_parte(&state, settled, &token),
                    participant_score: participante
                        .and_then(|uid| scores.get(&uid).copied()),
                    participant_user_id: participante,
                })
                .collect(),
            pending_amount: Money::new(pendente),
            balance: Money::new(saldo),
            created_at,
        });
    }

    Ok(Json(out))
}

/// Uma parte em aberto do usuário logado (ele foi ligado pelo e-mail ao
/// dividir). É a lista "você deve": sem ela, quem só recebe o link não vê
/// no app o que deve nem quando vence.
#[derive(Serialize)]
pub struct MinhaParte {
    pub split_id: Uuid,
    pub description: String,
    pub valor: Money,
    pub vence_em: chrono::DateTime<chrono::Utc>,
    /// Quem dividiu.
    pub dono: String,
}

/// GET /splits/minhas-partes
pub async fn minhas_partes(
    State(state): State<AppState>,
    auth: crate::auth::AuthUser,
) -> AppResult<Json<Vec<MinhaParte>>> {
    let linhas = sqlx::query_as::<_, (Uuid, String, Decimal, chrono::DateTime<chrono::Utc>, String)>(
        "SELECT s.id, s.description, p.owed_amount, s.vence_em,
                COALESCE(u.display_name, u.email)
           FROM expense_split_parts p
           JOIN expense_splits s ON s.id = p.split_id
           JOIN wallets w ON w.id = s.wallet_id
           JOIN users u ON u.id = w.user_id
          WHERE p.participant_user_id = $1 AND p.settled_at IS NULL
          ORDER BY s.vence_em",
    )
    .bind(auth.user_id())
    .fetch_all(&state.db)
    .await?;

    Ok(Json(
        linhas
            .into_iter()
            .map(|(split_id, description, valor, vence_em, dono)| MinhaParte {
                split_id,
                description,
                valor: Money::new(valor),
                vence_em,
                dono,
            })
            .collect(),
    ))
}

// ── helpers ──────────────────────────────────────────────────────────────────

async fn buscar(state: &AppState, id: Uuid, wallet: Uuid) -> AppResult<SplitResponse> {
    let row = sqlx::query_as::<
        _,
        (
            String,
            Decimal,
            String,
            chrono::DateTime<chrono::Utc>,
            chrono::DateTime<chrono::Utc>,
        ),
    >(
        "SELECT description, total_amount, currency, created_at, vence_em
           FROM expense_splits WHERE id = $1 AND wallet_id = $2",
    )
    .bind(id)
    .bind(wallet)
    .fetch_optional(&state.db)
    .await?
    .ok_or(AppError::NaoEncontrado("Divisão não encontrada.".into()))?;

    let parts = sqlx::query_as::<
        _,
        (
            Uuid,
            String,
            Decimal,
            bool,
            Option<chrono::DateTime<chrono::Utc>>,
            String,
            Option<Uuid>,
        ),
    >(
        "SELECT id, participant_name, owed_amount, settled_at IS NOT NULL, settled_at, share_token, participant_user_id
           FROM expense_split_parts WHERE split_id = $1 ORDER BY created_at",
    )
    .bind(id)
    .fetch_all(&state.db)
    .await?;

    let pendente: Decimal = parts.iter().filter(|p| !p.3).map(|p| p.2).sum();
    let (saldo, _) = ledger::saldo(&state.db, wallet).await?;

    // Score dos participantes ligados (mesmo número que eles veem na home).
    let mut scores: HashMap<Uuid, i32> = HashMap::new();
    for p in &parts {
        if let Some(uid) = p.6 {
            if !scores.contains_key(&uid) {
                let (score, _) =
                    crate::routes::caixinhas::score_do_dono(&state.db, uid).await?;
                scores.insert(uid, score);
            }
        }
    }

    Ok(SplitResponse {
        id,
        description: row.0,
        total_amount: Money::new(row.1),
        currency: row.2,
        vence_em: row.4,
        parts: parts
            .into_iter()
            .map(|(pid, name, owed, settled, at, token, participante)| SplitPartResponse {
                id: pid,
                name,
                owed_amount: Money::new(owed),
                is_settled: settled,
                settled_at: at,
                link: link_da_parte(&state, settled, &token),
                participant_user_id: participante,
                participant_score: participante
                    .and_then(|uid| scores.get(&uid).copied()),
            })
            .collect(),
        pending_amount: Money::new(pendente),
        balance: Money::new(saldo),
        created_at: row.3,
    })
}
/// Link público da parte — é o que o dono manda no WhatsApp. `None` quando já
/// está quitada: link de coisa paga só gera cobrança repetida.
fn link_da_parte(state: &AppState, quitada: bool, token: &str) -> Option<String> {
    if quitada {
        None
    } else {
        Some(format!("{}/cobranca/parte/{token}/pagar", state.public_base_url))
    }
}

/// Quita uma parte dentro da transação de quem chamou (o dono clicando, ou o
/// webhook do Mercado Pago confirmando). Ledger primeiro: se ele recusar, a
/// parte continua pendente e nada fica pela metade.
pub(crate) async fn quitar_parte(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    wallet: Uuid,
    split_id: Uuid,
    part_id: Uuid,
    nome: &str,
    valor: Decimal,
    user_id: Uuid,
    mp_payment_id: Option<&str>,
) -> AppResult<()> {
    let transaction_id = ledger::postar_em_com_categoria(
        tx,
        wallet,
        TransactionType::Settlement,
        Money::new(valor),
        Some(&format!("Quitação de {nome}")),
        Some(serde_json::json!({ "split_id": split_id, "part_id": part_id })),
        None,
        Some(user_id),
    )
    .await?;

    let rows = sqlx::query(
        "UPDATE expense_split_parts
            SET settled_at = now(), settled_transaction_id = $3, mp_payment_id = $4
          WHERE id = $1 AND split_id = $2 AND settled_at IS NULL",
    )
    .bind(part_id)
    .bind(split_id)
    .bind(transaction_id)
    .bind(mp_payment_id)
    .execute(&mut **tx)
    .await?;

    if rows.rows_affected() == 0 {
        // Corrida defensiva: desfaz TUDO — o ledger não pode ficar com crédito
        // órfão de uma parte não quitada.
        tracing::warn!(%split_id, %part_id, "quitação concorrente; transação desfeita");
        return Err(AppError::Conflict("parte já quitada".into()));
    }

    Ok(())
}

struct PartePublica {
    id: Uuid,
    /// Quem recebe a cota: o dono da carteira. É o token dele que cria a
    /// preferência, então o dinheiro cai na conta dele, não na da aplicação.
    dono: Uuid,
    name: String,
    owed_amount: Decimal,
    settled: bool,
    description: String,
    cobrador: Option<String>,
}

async fn por_token_parte(state: &AppState, token: &str) -> AppResult<PartePublica> {
    let token = token.trim().to_ascii_lowercase();
    if token.len() != 32 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(AppError::NaoEncontrado("Divisão não encontrada.".into()));
    }
    let row = sqlx::query_as::<_, (
        Uuid,
        Uuid,
        String,
        Decimal,
        bool,
        String,
        Option<String>,
        Uuid,
    )>(
        "SELECT p.id, p.split_id, p.participant_name, p.owed_amount, p.settled_at IS NOT NULL,
                s.description, u.display_name, w.user_id
           FROM expense_split_parts p
           JOIN expense_splits s ON s.id = p.split_id
           JOIN wallets w ON w.id = s.wallet_id
           JOIN users u ON u.id = w.user_id
          WHERE p.share_token = $1 AND w.status = 'ACTIVE'",
    )
    .bind(&token)
    .fetch_optional(&state.db)
    .await?
    .ok_or(AppError::NaoEncontrado("Divisão não encontrada.".into()))?;

    Ok(PartePublica {
        id: row.0,
        dono: row.7,
        name: row.2,
        owed_amount: row.3,
        settled: row.4,
        description: row.5,
        cobrador: row.6.filter(|n| !n.trim().is_empty()),
    })
}

/// GET /cobranca/parte/{token}/pagar — a cota de uma divisão, pública.
pub async fn pagina_parte(
    State(state): State<AppState>,
    Path(token): Path<String>,
) -> AppResult<Html<String>> {
    let p = por_token_parte(&state, &token).await?;

    let conectada = crate::routes::mp_conta::conectada(&state, p.dono).await;

    // Brick na própria página, igual à cobrança e ao Premium.
    if !p.settled && conectada {
        return match state.mp.public_key() {
            Some(chave) => Ok(charges::pagina_brick(
                "DIVISÃO",
                p.owed_amount,
                &format!("{} · {}", p.name, p.description),
                &format!("/cobranca/parte/{token}/pagar"),
                chave,
            )),
            None => Ok(charges::pagina(
                "DIVISÃO",
                p.owed_amount,
                &format!("{} · {}", p.name, p.description),
                p.cobrador.as_deref(),
                "",
                "<p class=\"aviso\">Não deu para carregar o pagamento. Tente de novo em instantes.</p>",
            )),
        };
    }

    let acao = if p.settled {
        "<p class=\"aviso ok\">Pagamento confirmado.</p>"
    } else if !conectada {
        "<p class=\"aviso\">Quem dividiu ainda não conectou a conta do Mercado Pago. \
         Combine o Pix direto — o link volta a funcionar depois da conexão.</p>"
    } else {
        "<p class=\"aviso\">Não deu para carregar o pagamento. Tente de novo em instantes.</p>"
    };

    Ok(charges::pagina(
        "DIVISÃO",
        p.owed_amount,
        &format!("{} · {}", p.name, p.description),
        p.cobrador.as_deref(),
        "",
        acao,
    ))
}

/// POST /cobranca/parte/{token}/pagar — cria o pagamento do Brick na conta
/// de quem dividiu. Público: o participante não tem conta nem sessão.
pub async fn pagar_pela_parte(
    State(state): State<AppState>,
    Path(token): Path<String>,
    Json(mut corpo): Json<serde_json::Value>,
) -> AppResult<Json<serde_json::Value>> {
    let p = por_token_parte(&state, &token).await?;
    if p.settled {
        return Err(AppError::Conflict("esta cota já foi paga".to_string()));
    }

    // Mesma razão da cobrança: sem token do dono, o pagamento usaria a conta
    // da aplicação e o dinheiro de terceiro entraria nela.
    let Some(dono) = crate::routes::mp_conta::token_do_dono(&state, p.dono).await? else {
        return Err(AppError::Validation(
            "Quem dividiu ainda não conectou a conta do Mercado Pago.".to_string(),
        ));
    };

    // Pix já criado numa tentativa anterior: devolve o mesmo pagamento.
    let existente = sqlx::query_scalar::<_, Option<String>>(
        "SELECT mp_payment_id FROM expense_split_parts WHERE id = $1",
    )
    .bind(p.id)
    .fetch_one(&state.db)
    .await?;
    if let Some(pid) = existente {
        return Ok(Json(state.mp.pagamento_bruto(&pid, Some(&dono)).await?));
    }

    // Fronteira de confiança: o aparelho manda o meio de pagamento, nunca o
    // preço nem a quem o dinheiro se refere.
    corpo["transaction_amount"] = serde_json::json!(
        p.owed_amount
            .to_string()
            .parse::<f64>()
            .map_err(|e| AppError::InvalidAmount(format!("valor inválido: {e}")))?
    );
    corpo["description"] = serde_json::json!(format!("{} · {}", p.name, p.description));
    corpo["external_reference"] = serde_json::json!(format!("parte:{}", p.id));
    let taxa = crate::mercadopago::taxa_da_transacao(p.owed_amount);
    if taxa > Decimal::ZERO {
        corpo["marketplace_fee"] = serde_json::json!(
            taxa.to_string()
                .parse::<f64>()
                .map_err(|e| AppError::InvalidAmount(format!("valor inválido: {e}")))?
        );
    }

    let pago = state.mp.criar_pagamento(corpo, Some(&dono)).await?;

    let pagamento_id = pago
        .get("id")
        .map(|v| v.to_string().trim_matches('"').to_string())
        .unwrap_or_default();
    if !pagamento_id.is_empty() {
        // Só grava se ainda não houver pagamento: dois POSTs simultâneos não
        // podem deixar dois pagamentos pendentes para a mesma cota.
        let gravada = sqlx::query(
            "UPDATE expense_split_parts SET mp_payment_id = $2
              WHERE id = $1 AND mp_payment_id IS NULL",
        )
        .bind(p.id)
        .bind(&pagamento_id)
        .execute(&state.db)
        .await?;
        if gravada.rows_affected() == 0 {
            let atual = sqlx::query_scalar::<_, String>(
                "SELECT mp_payment_id FROM expense_split_parts WHERE id = $1",
            )
            .bind(p.id)
            .fetch_one(&state.db)
            .await?;
            return Ok(Json(state.mp.pagamento_bruto(&atual, Some(&dono)).await?));
        }
    }

    Ok(Json(pago))
}
