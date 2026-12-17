//! Dashboard administrativo do dono: HTML/CSS/JS servido por este módulo
//! (fora do app Android) e os endpoints JSON que ele consome.
//!
//! Tudo aqui é interno. O token (`X-Admin-Token`) é a única porta: não há
//! login de usuário, e nenhum dado sai sem ele. As leituras são agregados e
//! listas operacionais (usuários, transações, códigos, ofertas); dados de
//! pagamento de terceiros (tokens do Mercado Pago, hash de código) nunca são
//! selecionados.
//!
//! O dinheiro segue a regra do projeto: `Decimal` no banco e string no JSON,
//! nunca float. O HTML calcula em centavos inteiros.

use axum::Json;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Utc};
use rust_decimal::prelude::ToPrimitive;
use rust_decimal::{Decimal, RoundingStrategy};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::auth::admin::exigir_admin;
use crate::error::AppResult;
use crate::routes::billing;
use crate::state::AppState;

const PAGINA_PADRAO: i64 = 50;
const PAGINA_MAXIMA: i64 = 200;

const INDEX_HTML: &str = include_str!("../admin_ui/index.html");
const APP_CSS: &str = include_str!("../admin_ui/app.css");
const APP_JS: &str = include_str!("../admin_ui/app.js");

const CSP: &str = "default-src 'self'; img-src 'self' https: data:; \
style-src 'self' 'unsafe-inline'; script-src 'self'; connect-src 'self'; \
frame-ancestors 'none'; base-uri 'none'; form-action 'self'";

fn dinheiro(valor: Decimal) -> String {
    // Média/MRR podem ter mais de 2 casas; o Display com precisão trunca em
    // vez de arredondar, então arredonda antes de formatar.
    let duas_casas = valor.round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero);
    format!("{duas_casas:.2}")
}

fn asset(corpo: &'static str, content_type: &'static str) -> Response {
    let mut resposta = corpo.into_response();
    let h = resposta.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(CSP),
    );
    resposta
}

pub async fn pagina() -> Response {
    asset(INDEX_HTML, "text/html; charset=utf-8")
}

pub async fn css() -> Response {
    asset(APP_CSS, "text/css; charset=utf-8")
}

pub async fn js() -> Response {
    asset(APP_JS, "text/javascript; charset=utf-8")
}

#[derive(Deserialize)]
pub struct Paginacao {
    limit: Option<i64>,
    offset: Option<i64>,
}

fn limites(limit: Option<i64>, offset: Option<i64>) -> (i64, i64) {
    (
        limit.unwrap_or(PAGINA_PADRAO).clamp(1, PAGINA_MAXIMA),
        offset.unwrap_or(0).max(0),
    )
}

#[derive(Deserialize)]
pub struct ConsultaUsuarios {
    limit: Option<i64>,
    offset: Option<i64>,
    busca: Option<String>,
}

#[derive(sqlx::FromRow)]
struct UsuarioLinha {
    id: Uuid,
    email: String,
    nome: Option<String>,
    criado_em: DateTime<Utc>,
    status: String,
    deletado_em: Option<DateTime<Utc>>,
    plano: Option<String>,
    assinatura_status: Option<String>,
    assinatura_fim: Option<DateTime<Utc>>,
    provedor: Option<String>,
    carteira_status: Option<String>,
    mp_conectado: bool,
    saldo: Decimal,
}

#[derive(Serialize)]
struct UsuarioAdmin {
    id: Uuid,
    email: String,
    nome: Option<String>,
    criado_em: DateTime<Utc>,
    status: String,
    deletado: bool,
    plano: Option<String>,
    assinatura_status: Option<String>,
    assinatura_vigente: bool,
    assinatura_fim: Option<DateTime<Utc>>,
    provedor: Option<String>,
    carteira_status: Option<String>,
    mp_conectado: bool,
    saldo: String,
}

/// `GET /admin/usuarios?limit=&offset=&busca=` — lista operacional, sem hash
/// de senha nem qualquer segredo.
pub async fn usuarios(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<ConsultaUsuarios>,
) -> AppResult<Json<Value>> {
    exigir_admin(&state, &headers)?;
    let (limit, offset) = limites(q.limit, q.offset);
    let busca = q.busca.unwrap_or_default().trim().to_string();
    let agora = Utc::now();

    const SELECT: &str = "\
        SELECT u.id, u.email, u.display_name AS nome, u.created_at AS criado_em,
               u.status, u.deleted_at AS deletado_em,
               a.plano, a.status AS assinatura_status, a.periodo_fim AS assinatura_fim,
               a.provider AS provedor, w.status AS carteira_status,
               (m.user_id IS NOT NULL) AS mp_conectado,
               COALESCE((
                   SELECT SUM(le.credit - le.debit)
                     FROM ledger_accounts la
                     JOIN ledger_entries le ON le.account_id = la.id
                    WHERE la.wallet_id = w.id AND la.kind = 'USER_AVAILABLE'
               ), 0) AS saldo
          FROM users u
          LEFT JOIN wallets w ON w.user_id = u.id
          LEFT JOIN assinaturas a ON a.user_id = u.id
          LEFT JOIN mp_contas m ON m.user_id = u.id";

    let (total, linhas): (i64, Vec<UsuarioLinha>) = if busca.is_empty() {
        let total = sqlx::query_scalar("SELECT count(*) FROM users")
            .fetch_one(&state.db)
            .await?;
        let linhas = sqlx::query_as(&format!(
            "{SELECT} ORDER BY u.created_at DESC, u.id DESC LIMIT $1 OFFSET $2"
        ))
        .bind(limit)
        .bind(offset)
        .fetch_all(&state.db)
        .await?;
        (total, linhas)
    } else {
        let filtro = "u.email ILIKE '%' || $1 || '%' \
                      OR COALESCE(u.display_name, '') ILIKE '%' || $1 || '%'";
        let total = sqlx::query_scalar(&format!(
            "SELECT count(*) FROM users u WHERE {filtro}"
        ))
        .bind(&busca)
        .fetch_one(&state.db)
        .await?;
        let linhas = sqlx::query_as(&format!(
            "{SELECT} WHERE {filtro} ORDER BY u.created_at DESC, u.id DESC LIMIT $2 OFFSET $3"
        ))
        .bind(&busca)
        .bind(limit)
        .bind(offset)
        .fetch_all(&state.db)
        .await?;
        (total, linhas)
    };

    let itens: Vec<UsuarioAdmin> = linhas
        .into_iter()
        .map(|l| {
            let vigente = l.assinatura_status.as_deref() == Some("ACTIVE")
                && l.assinatura_fim.map(|f| f > agora).unwrap_or(false);
            UsuarioAdmin {
                id: l.id,
                email: l.email,
                nome: l.nome,
                criado_em: l.criado_em,
                status: l.status,
                deletado: l.deletado_em.is_some(),
                plano: l.plano,
                assinatura_status: l.assinatura_status,
                assinatura_vigente: vigente,
                assinatura_fim: l.assinatura_fim,
                provedor: l.provedor,
                carteira_status: l.carteira_status,
                mp_conectado: l.mp_conectado,
                saldo: dinheiro(l.saldo),
            }
        })
        .collect();

    Ok(Json(json!({
        "itens": itens,
        "total": total,
        "limit": limit,
        "offset": offset,
        "busca": busca,
    })))
}

#[derive(sqlx::FromRow)]
struct TransacaoLinha {
    id: Uuid,
    email: String,
    tipo: String,
    descricao: Option<String>,
    valor: Decimal,
    status: String,
    criado_em: DateTime<Utc>,
}

#[derive(Serialize)]
struct TransacaoAdmin {
    id: Uuid,
    email: String,
    tipo: String,
    descricao: Option<String>,
    valor: String,
    status: String,
    criado_em: DateTime<Utc>,
}

/// `GET /admin/transacoes?limit=&offset=` — ledger global (lançamentos, não
/// saldo). Só leitura; o ledger continua sendo a fonte do saldo.
pub async fn transacoes(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<Paginacao>,
) -> AppResult<Json<Value>> {
    exigir_admin(&state, &headers)?;
    let (limit, offset) = limites(q.limit, q.offset);

    let total: i64 = sqlx::query_scalar("SELECT count(*) FROM ledger_transactions")
        .fetch_one(&state.db)
        .await?;
    let linhas: Vec<TransacaoLinha> = sqlx::query_as(
        "SELECT t.id, u.email, t.type AS tipo, t.description AS descricao,
                t.amount AS valor, t.status, t.created_at AS criado_em
           FROM ledger_transactions t
           JOIN wallets w ON w.id = t.wallet_id
           JOIN users u ON u.id = w.user_id
          ORDER BY t.created_at DESC, t.id DESC
          LIMIT $1 OFFSET $2",
    )
    .bind(limit)
    .bind(offset)
    .fetch_all(&state.db)
    .await?;

    let itens: Vec<TransacaoAdmin> = linhas
        .into_iter()
        .map(|l| TransacaoAdmin {
            id: l.id,
            email: l.email,
            tipo: l.tipo,
            descricao: l.descricao,
            valor: dinheiro(l.valor),
            status: l.status,
            criado_em: l.criado_em,
        })
        .collect();

    Ok(Json(json!({
        "itens": itens,
        "total": total,
        "limit": limit,
        "offset": offset,
    })))
}

#[derive(sqlx::FromRow)]
struct CodigoLinha {
    id: Uuid,
    plano: String,
    dias: i32,
    criado_em: DateTime<Utc>,
    expira_em: DateTime<Utc>,
    usado_em: Option<DateTime<Utc>>,
    usado_por_email: Option<String>,
}

/// `GET /admin/codigos?limit=&offset=` — códigos de ativação sem o hash (o
/// código cru só existe na resposta da emissão e no e-mail de quem comprou).
pub async fn codigos(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<Paginacao>,
) -> AppResult<Json<Value>> {
    exigir_admin(&state, &headers)?;
    let (limit, offset) = limites(q.limit, q.offset);
    let agora = Utc::now();

    let total: i64 = sqlx::query_scalar("SELECT count(*) FROM codigos_ativacao")
        .fetch_one(&state.db)
        .await?;
    let linhas: Vec<CodigoLinha> = sqlx::query_as(
        "SELECT c.id, c.plano, c.dias, c.criado_em, c.expira_em, c.usado_em,
                u.email AS usado_por_email
           FROM codigos_ativacao c
           LEFT JOIN users u ON u.id = c.usado_por
          ORDER BY c.criado_em DESC, c.id DESC
          LIMIT $1 OFFSET $2",
    )
    .bind(limit)
    .bind(offset)
    .fetch_all(&state.db)
    .await?;

    let itens: Vec<Value> = linhas
        .into_iter()
        .map(|l| {
            json!({
                "id": l.id,
                "plano": l.plano,
                "dias": l.dias,
                "criado_em": l.criado_em,
                "expira_em": l.expira_em,
                "usado_em": l.usado_em,
                "usado_por_email": l.usado_por_email,
                "disponivel": l.usado_em.is_none() && l.expira_em > agora,
            })
        })
        .collect();

    Ok(Json(json!({
        "itens": itens,
        "total": total,
        "limit": limit,
        "offset": offset,
    })))
}

/// `GET /admin/parceiros` — todas as ofertas, inclusive as desativadas.
/// A rota pública do app (`GET /parceiros`) continua devolvendo só ativas.
pub async fn parceiros(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    exigir_admin(&state, &headers)?;
    let linhas: Vec<(Uuid, String, String, Option<String>, String, bool, DateTime<Utc>)> =
        sqlx::query_as(
            "SELECT id, loja, titulo, imagem_url, destino_url, ativo, criado_em
               FROM parceiros_ofertas
              ORDER BY criado_em DESC, id DESC",
        )
        .fetch_all(&state.db)
        .await?;

    let itens: Vec<Value> = linhas
        .into_iter()
        .map(
            |(id, loja, titulo, imagem_url, destino_url, ativo, criado_em)| {
                json!({
                    "id": id,
                    "loja": loja,
                    "titulo": titulo,
                    "imagem_url": imagem_url,
                    "destino_url": destino_url,
                    "ativo": ativo,
                    "criado_em": criado_em,
                })
            },
        )
        .collect();

    Ok(Json(json!({ "itens": itens, "total": itens.len() })))
}

#[derive(sqlx::FromRow)]
struct SerieLinha {
    dia: chrono::NaiveDate,
    novos_usuarios: i64,
    transacoes: i64,
    volume: Decimal,
    receita: Decimal,
}

fn percentual(parte: i64, maximo: i64) -> i64 {
    if maximo <= 0 || parte <= 0 {
        0
    } else {
        ((parte * 100) + maximo / 2) / maximo
    }
}

/// `GET /admin/resumo` — números do negócio calculados no servidor.
///
/// Receita confirmada = `premium_checkouts.concluido_em IS NOT NULL` (o que o
/// Mercado Pago confirmou). MRR/ARR são estimativas pelos preços de tabela
/// (`PRECO_MENSAL`/`PRECO_ANUAL`) das assinaturas ativas pagas (MP/Play);
/// cortesias e códigos ficam separados para não inflar receita.
pub async fn resumo(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    exigir_admin(&state, &headers)?;
    let db = &state.db;

    let (usuarios_total, usuarios_ativos, usuarios_7d, usuarios_30d): (i64, i64, i64, i64) =
        sqlx::query_as(
            "SELECT count(*)::bigint,
                    count(*) FILTER (WHERE deleted_at IS NULL)::bigint,
                    count(*) FILTER (WHERE created_at >= now() - interval '7 days')::bigint,
                    count(*) FILTER (WHERE created_at >= now() - interval '30 days')::bigint
               FROM users",
        )
        .fetch_one(db)
        .await?;

    let assinaturas_por_provedor: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT provider, plano, count(*)::bigint
           FROM assinaturas
          WHERE status = 'ACTIVE' AND periodo_fim > now()
          GROUP BY provider, plano
          ORDER BY provider, plano",
    )
    .fetch_all(db)
    .await?;

    let mut assinaturas_ativas = 0i64;
    let mut assinaturas_pagas = 0i64;
    let mut mensal_pagas = 0i64;
    let mut anual_pagas = 0i64;
    let mut por_provedor = Vec::new();
    for (provedor, plano, quantidade) in &assinaturas_por_provedor {
        assinaturas_ativas += quantidade;
        let paga = provedor == "mercadopago" || provedor == "play";
        if paga {
            assinaturas_pagas += quantidade;
            if plano == "mensal" {
                mensal_pagas += quantidade;
            } else if plano == "anual" {
                anual_pagas += quantidade;
            }
        }
        por_provedor.push(json!({
            "provedor": provedor,
            "plano": plano,
            "quantidade": quantidade,
        }));
    }

    let vencendo_7d: i64 = sqlx::query_scalar(
        "SELECT count(*)::bigint
           FROM assinaturas
          WHERE status = 'ACTIVE' AND periodo_fim > now()
            AND periodo_fim <= now() + interval '7 days'",
    )
    .fetch_one(db)
    .await?;

    let preco_mensal: Decimal = billing::PRECO_MENSAL.parse().unwrap_or(Decimal::ZERO);
    let preco_anual: Decimal = billing::PRECO_ANUAL.parse().unwrap_or(Decimal::ZERO);
    let mensal_dec = Decimal::from(mensal_pagas);
    let anual_dec = Decimal::from(anual_pagas);
    let mrr = preco_mensal * mensal_dec + (preco_anual / Decimal::from(12)) * anual_dec;
    let arr = preco_mensal * Decimal::from(mensal_pagas * 12) + preco_anual * anual_dec;

    let (checkouts_criados, checkouts_concluidos, receita_total, receita_30d): (
        i64,
        i64,
        Decimal,
        Decimal,
    ) = sqlx::query_as(
        "SELECT count(*)::bigint,
                count(*) FILTER (WHERE concluido_em IS NOT NULL)::bigint,
                COALESCE(SUM(valor) FILTER (WHERE concluido_em IS NOT NULL), 0),
                COALESCE(SUM(valor) FILTER (WHERE concluido_em IS NOT NULL
                                           AND concluido_em >= now() - interval '30 days'), 0)
           FROM premium_checkouts",
    )
    .fetch_one(db)
    .await?;
    let ticket_medio = if checkouts_concluidos > 0 {
        receita_total / Decimal::from(checkouts_concluidos)
    } else {
        Decimal::ZERO
    };

    let carteiras: i64 = sqlx::query_scalar("SELECT count(*)::bigint FROM wallets")
        .fetch_one(db)
        .await?;
    let (transacoes_total, transacoes_30d): (i64, i64) = sqlx::query_as(
        "SELECT count(*)::bigint,
                count(*) FILTER (WHERE created_at >= now() - interval '30 days')::bigint
           FROM ledger_transactions",
    )
    .fetch_one(db)
    .await?;
    let volume_postado: Decimal = sqlx::query_scalar(
        "SELECT COALESCE(SUM(amount), 0) FROM ledger_transactions WHERE status = 'POSTED'",
    )
    .fetch_one(db)
    .await?;
    let (debitos, creditos): (Decimal, Decimal) = sqlx::query_as(
        "SELECT COALESCE(SUM(debit), 0), COALESCE(SUM(credit), 0) FROM ledger_entries",
    )
    .fetch_one(db)
    .await?;
    let saldo_total: Decimal = sqlx::query_scalar(
        "SELECT COALESCE(SUM(e.credit - e.debit), 0)
           FROM ledger_entries e
           JOIN ledger_accounts a ON a.id = e.account_id
          WHERE a.kind = 'USER_AVAILABLE'",
    )
    .fetch_one(db)
    .await?;

    let por_tipo_linhas: Vec<(String, i64, Decimal)> = sqlx::query_as(
        "SELECT type, count(*)::bigint, COALESCE(SUM(amount), 0)
           FROM ledger_transactions
          WHERE status = 'POSTED'
          GROUP BY type
          ORDER BY count(*) DESC, type",
    )
    .fetch_all(db)
    .await?;
    let por_tipo: Vec<Value> = por_tipo_linhas
        .into_iter()
        .map(|(tipo, quantidade, volume)| {
            json!({
                "tipo": tipo,
                "quantidade": quantidade,
                "volume": dinheiro(volume),
            })
        })
        .collect();

    let (
        cobrancas_total,
        cobrancas_pendentes,
        cobrancas_recebidas,
        cobrancas_canceladas,
        cobrancas_valor_pendente,
        cobrancas_valor_recebido,
    ): (i64, i64, i64, i64, Decimal, Decimal) = sqlx::query_as(
        "SELECT count(*)::bigint,
                count(*) FILTER (WHERE status = 'PENDING')::bigint,
                count(*) FILTER (WHERE status = 'RECEIVED')::bigint,
                count(*) FILTER (WHERE status = 'CANCELED')::bigint,
                COALESCE(SUM(amount) FILTER (WHERE status = 'PENDING'), 0),
                COALESCE(SUM(amount) FILTER (WHERE status = 'RECEIVED'), 0)
           FROM charges",
    )
    .fetch_one(db)
    .await?;

    let (boletos_total, boletos_pendentes, boletos_pagos, boletos_cancelados, boletos_valor_pendente, boletos_valor_pago): (i64, i64, i64, i64, Decimal, Decimal) = sqlx::query_as(
        "SELECT count(*)::bigint,
                count(*) FILTER (WHERE status = 'PENDING')::bigint,
                count(*) FILTER (WHERE status = 'PAID')::bigint,
                count(*) FILTER (WHERE status = 'CANCELED')::bigint,
                COALESCE(SUM(amount) FILTER (WHERE status = 'PENDING'), 0),
                COALESCE(SUM(amount) FILTER (WHERE status = 'PAID'), 0)
           FROM bills",
    )
    .fetch_one(db)
    .await?;

    let (parceiros_total, parceiros_ativos): (i64, i64) = sqlx::query_as(
        "SELECT count(*)::bigint, count(*) FILTER (WHERE ativo)::bigint
           FROM parceiros_ofertas",
    )
    .fetch_one(db)
    .await?;

    let (codigos_total, codigos_usados, codigos_disponiveis, codigos_expirados): (
        i64,
        i64,
        i64,
        i64,
    ) = sqlx::query_as(
        "SELECT count(*)::bigint,
                count(*) FILTER (WHERE usado_em IS NOT NULL)::bigint,
                count(*) FILTER (WHERE usado_em IS NULL AND expira_em > now())::bigint,
                count(*) FILTER (WHERE usado_em IS NULL AND expira_em <= now())::bigint
           FROM codigos_ativacao",
    )
    .fetch_one(db)
    .await?;

    let serie_linhas: Vec<SerieLinha> = sqlx::query_as(
        "WITH dias AS (
             SELECT ((now() AT TIME ZONE 'UTC')::date - gs) AS dia
               FROM generate_series(0, 29) AS gs
         ),
         usuarios AS (
             SELECT (created_at AT TIME ZONE 'UTC')::date AS dia, count(*)::bigint AS qtd
               FROM users
              WHERE created_at >= now() - interval '30 days'
              GROUP BY 1
         ),
         tx AS (
             SELECT (created_at AT TIME ZONE 'UTC')::date AS dia,
                    count(*)::bigint AS qtd,
                    COALESCE(SUM(amount), 0) AS volume
               FROM ledger_transactions
              WHERE status = 'POSTED' AND created_at >= now() - interval '30 days'
              GROUP BY 1
         ),
         receita AS (
             SELECT (concluido_em AT TIME ZONE 'UTC')::date AS dia,
                    COALESCE(SUM(valor), 0) AS valor
               FROM premium_checkouts
              WHERE concluido_em IS NOT NULL
                AND concluido_em >= now() - interval '30 days'
              GROUP BY 1
         )
         SELECT d.dia,
                COALESCE(u.qtd, 0)::bigint AS novos_usuarios,
                COALESCE(t.qtd, 0)::bigint AS transacoes,
                COALESCE(t.volume, 0) AS volume,
                COALESCE(r.valor, 0) AS receita
           FROM dias d
           LEFT JOIN usuarios u ON u.dia = d.dia
           LEFT JOIN tx t ON t.dia = d.dia
           LEFT JOIN receita r ON r.dia = d.dia
          ORDER BY d.dia",
    )
    .fetch_all(db)
    .await?;

    let max_usuarios = serie_linhas
        .iter()
        .map(|l| l.novos_usuarios)
        .max()
        .unwrap_or(0);
    let max_transacoes = serie_linhas
        .iter()
        .map(|l| l.transacoes)
        .max()
        .unwrap_or(0);
    let max_receita = serie_linhas
        .iter()
        .map(|l| l.receita)
        .max()
        .unwrap_or(Decimal::ZERO);

    let serie: Vec<Value> = serie_linhas
        .into_iter()
        .map(|l| {
            let receita_pct = if max_receita > Decimal::ZERO {
                ((l.receita * Decimal::from(100)) / max_receita)
                    .round()
                    .to_i64()
                    .unwrap_or(0)
            } else {
                0
            };
            json!({
                "data": l.dia.to_string(),
                "novos_usuarios": l.novos_usuarios,
                "usuarios_pct": percentual(l.novos_usuarios, max_usuarios),
                "transacoes": l.transacoes,
                "transacoes_pct": percentual(l.transacoes, max_transacoes),
                "volume": dinheiro(l.volume),
                "receita": dinheiro(l.receita),
                "receita_pct": receita_pct,
            })
        })
        .collect();

    Ok(Json(json!({
        "gerado_em": Utc::now(),
        "precos": {
            "mensal": dinheiro(preco_mensal),
            "anual": dinheiro(preco_anual),
        },
        "usuarios": {
            "total": usuarios_total,
            "ativos": usuarios_ativos,
            "novos_7d": usuarios_7d,
            "novos_30d": usuarios_30d,
        },
        "assinaturas": {
            "ativas": assinaturas_ativas,
            "pagas": assinaturas_pagas,
            "mensal_pagas": mensal_pagas,
            "anual_pagas": anual_pagas,
            "vencendo_7d": vencendo_7d,
            "por_provedor": por_provedor,
            "mrr_estimado": dinheiro(mrr),
            "arr_estimado": dinheiro(arr),
        },
        "receita": {
            "checkouts_criados": checkouts_criados,
            "checkouts_concluidos": checkouts_concluidos,
            "confirmada_total": dinheiro(receita_total),
            "confirmada_30d": dinheiro(receita_30d),
            "ticket_medio": dinheiro(ticket_medio),
        },
        "ledger": {
            "carteiras": carteiras,
            "transacoes_total": transacoes_total,
            "transacoes_30d": transacoes_30d,
            "volume_postado": dinheiro(volume_postado),
            "saldo_total": dinheiro(saldo_total),
            "debitos": dinheiro(debitos),
            "creditos": dinheiro(creditos),
            "equilibrado": debitos == creditos,
            "por_tipo": por_tipo,
        },
        "cobrancas": {
            "total": cobrancas_total,
            "pendentes": cobrancas_pendentes,
            "recebidas": cobrancas_recebidas,
            "canceladas": cobrancas_canceladas,
            "valor_pendente": dinheiro(cobrancas_valor_pendente),
            "valor_recebido": dinheiro(cobrancas_valor_recebido),
        },
        "boletos": {
            "total": boletos_total,
            "pendentes": boletos_pendentes,
            "pagos": boletos_pagos,
            "cancelados": boletos_cancelados,
            "valor_pendente": dinheiro(boletos_valor_pendente),
            "valor_pago": dinheiro(boletos_valor_pago),
        },
        "parceiros": {
            "total": parceiros_total,
            "ativos": parceiros_ativos,
        },
        "codigos": {
            "total": codigos_total,
            "usados": codigos_usados,
            "disponiveis": codigos_disponiveis,
            "expirados": codigos_expirados,
        },
        "serie": serie,
    })))
}
