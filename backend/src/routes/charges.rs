//! Cobranças: pedir dinheiro a outra pessoa, gerar QR Code, receber.
//!
//! O KaveliPay NÃO é provedor de PIX nem processador. O QR gerado aqui é um
//! deep link do próprio app (`kavelipay://cobranca/<token>`), não um BR Code/EMV
//! — ver `payment::DemoPaymentProvider`. O token é o segredo de
//! compartilhamento (128 bits), não o id da cobrança.
//!
//! Uma cobrança tem duas pernas contábeis e elas NÃO podem ser confundidas:
//! cobrar registra um direito a receber (a carteira não muda); receber move o
//! dinheiro de fato. Uma rota que fizesse as duas de uma vez apareceria como
//! "ganhei R$ 50" ao simplesmente pedir.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Html;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::{AppError, AppResult};
use crate::ledger::{self, TransactionType};
use crate::money::Money;
use rust_decimal::Decimal;
use crate::payment::{DemoPaymentProvider, PaymentPayload, PaymentProvider};
use crate::state::wallet_ativa;
use crate::state::AppState;

/// Cobranças em aberto que uma carteira pode acumular. Não é regra de negócio
/// do usuário: é teto de abuso. Quem tiver 20 abertas recebe resposta clara em
/// vez de uma lista infinita que ninguém paga.
const PENDENTES_MAX: i64 = 20;

/// Tetos de valor em cobrança, vindos da config no boot.
#[derive(Debug, Clone, Copy)]
pub struct LimitesCobranca {
    pub teto: Decimal,
    pub teto_dia: Decimal,
    pub teto_novo: Decimal,
}

/// O valor que o Mercado Pago diz ter pago bate com o que a cobrança/cota pede.
///
/// `None` (campo ausente na resposta) não bloqueia; valor diferente bloqueia.
/// Sem isto, "MP confirmou um pagamento com esta referência" viraria "MP
/// confirmou que este valor foi pago" — e quem credita é sempre o valor do
/// recurso, nunca o do pagamento.
fn valor_confere(pago: Option<Decimal>, esperado: Decimal) -> bool {
    pago.is_none_or(|v| v == esperado)
}

/// Recusa a cobrança antes do INSERT quando ela passa do teto do produto.
///
/// Existe porque o pagador paga no Checkout Pro **da conta do próprio dono da
/// carteira**: é essa conta que o Mercado Pago bloqueia e cobra o chargeback.
/// Conta criada há cinco minutos pedindo R$ 5 mil é o padrão de fraude que
/// derruba a conta de quem cedeu o CPF — o teto baixo em conta nova é o que
/// impede o volume antes de existir histórico.
fn checar_limites(
    l: &LimitesCobranca,
    valor: Decimal,
    soma_24h: Decimal,
    pendentes: i64,
    conta_nova: bool,
) -> AppResult<()> {
    let reais = |v: Decimal| format!("R$ {:.2}", v).replace('.', ",");

    if valor > l.teto {
        return Err(AppError::NaoValido(format!(
            "o limite por cobrança é {}. Ajuste o valor.",
            reais(l.teto)
        )));
    }
    // Conta nova tem teto menor: fraude precisa de volume rápido.
    let teto_dia = if conta_nova {
        l.teto_novo.min(l.teto_dia)
    } else {
        l.teto_dia
    };
    if soma_24h + valor > teto_dia {
        return Err(AppError::NaoValido(format!(
            "o limite de cobranças é {} por dia. Tente de novo amanhã.",
            reais(teto_dia)
        )));
    }
    if pendentes >= PENDENTES_MAX {
        return Err(AppError::NaoValido(format!(
            "você já tem {PENDENTES_MAX} cobranças em aberto. \
             Cancele alguma ou aguarde o pagamento."
        )));
    }
    Ok(())
}

#[derive(Deserialize)]
pub struct NewCharge {
    pub description: String,
    pub amount: Money,
    pub debtor_name: Option<String>,
    pub due_date: Option<String>,
}

#[derive(Serialize)]
pub struct ChargeResponse {
    pub id: Uuid,
    pub description: String,
    pub amount: Money,
    pub currency: String,
    pub debtor_name: Option<String>,
    pub due_date: Option<chrono::NaiveDate>,
    /// PENDING | RECEIVED | CANCELED
    pub status: String,
    pub received_at: Option<chrono::DateTime<chrono::Utc>>,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Serialize)]
pub struct ChargeWithQr {
    #[serde(flatten)]
    pub charge: ChargeResponse,
    pub qr: PaymentPayload,
}

#[derive(Deserialize)]
pub struct ChargeQuery {
    pub status: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

/// POST /charges
///
/// Cria a cobrança e devolve o QR. **Não gera lançamento no ledger**: pedir
/// dinheiro não é receber dinheiro. O valor a receber é o somatório das
/// cobranças PENDING; o primeiro e único toque na carteira é em
/// `POST /charges/{id}/receive`.
pub async fn create_charge(
    State(state): State<AppState>,
    auth: crate::auth::AuthUser,
    Json(req): Json<NewCharge>,
) -> AppResult<(StatusCode, Json<ChargeWithQr>)> {
    let description = req.description.trim();
    if description.is_empty() {
        return Err(AppError::Validation("descrição é obrigatória".into()));
    }
    if !req.amount.is_positive() {
        return Err(AppError::Validation("valor deve ser maior que zero".into()));
    }

    let due_date = req
        .due_date
        .as_deref()
        .map(str::trim)
        .map(|d| {
            chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d")
                .map_err(|_| AppError::Validation("due_date deve ser YYYY-MM-DD".into()))
        })
        .transpose()?;

    let wallet = wallet_ativa(&state, auth.user_id()).await?;

    let mut tx = state.db.begin().await?;

    // FOR UPDATE serializa cobranças simultâneas da mesma carteira: sem o
    // lock, N requests paralelos passariam todos pelo mesmo teto diário.
    sqlx::query("SELECT 1 FROM wallets WHERE id = $1 FOR UPDATE")
        .bind(wallet)
        .fetch_one(&mut *tx)
        .await?;

    let (soma_24h, pendentes, conta_nova) = sqlx::query_as::<_, (Decimal, i64, bool)>(
        "SELECT
           COALESCE((SELECT SUM(amount) FROM charges
                      WHERE wallet_id = $1 AND created_at > now() - interval '24 hours'), 0),
           (SELECT COUNT(*) FROM charges WHERE wallet_id = $1 AND status = 'PENDING'),
           (SELECT created_at > now() - interval '7 days' FROM users WHERE id = $2)",
    )
    .bind(wallet)
    .bind(auth.user_id())
    .fetch_one(&mut *tx)
    .await?;

    checar_limites(
        &state.limites_cobranca,
        req.amount.amount(),
        soma_24h,
        pendentes,
        conta_nova,
    )?;

    // O token vem do banco (DEFAULT da migration 0010), não do app: é o
    // segredo que vai no QR e a única coisa que quem recebe o link carrega.
    let (id, share_token) = sqlx::query_as::<_, (Uuid, String)>(
        "INSERT INTO charges (wallet_id, description, amount, due_date, debtor_name)
         SELECT w.id, $2, $3, $4, $5 FROM wallets w WHERE w.id = $1
         RETURNING id, share_token",
    )
    .bind(wallet)
    .bind(description)
    .bind(req.amount.amount())
    .bind(due_date)
    .bind(req.debtor_name.as_deref())
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;

    let charge = buscar(&state, id, wallet).await?;
    let qr = DemoPaymentProvider.qr_payload(&share_token);

    Ok((StatusCode::CREATED, Json(ChargeWithQr { charge, qr })))
}

/// GET /charges
pub async fn list_charges(
    State(state): State<AppState>,
    auth: crate::auth::AuthUser,
    Query(q): Query<ChargeQuery>,
) -> AppResult<Json<Vec<ChargeResponse>>> {
    let wallet = wallet_ativa(&state, auth.user_id()).await?;

    if let Some(s) = q.status.as_deref()
        && !matches!(s, "PENDING" | "RECEIVED" | "CANCELED")
    {
        return Err(AppError::Validation(format!(
            "status inválido: '{s}'. Use PENDING, RECEIVED ou CANCELED."
        )));
    }

    let linhas = sqlx::query_as::<_, (
        Uuid,
        String,
        rust_decimal::Decimal,
        String,
        Option<String>,
        Option<chrono::NaiveDate>,
        String,
        Option<chrono::DateTime<chrono::Utc>>,
        chrono::DateTime<chrono::Utc>,
    )>(
        "SELECT id, description, amount, currency, debtor_name, due_date,
                status, received_at, created_at
           FROM charges
          WHERE wallet_id = $1
            AND ($2::text IS NULL OR status = $2)
          ORDER BY created_at DESC
          LIMIT $3 OFFSET $4",
    )
    .bind(wallet)
    .bind(q.status.as_deref())
    .bind(q.limit.unwrap_or(50).clamp(1, 200))
    .bind(q.offset.unwrap_or(0).max(0))
    .fetch_all(&state.db)
    .await?;

    Ok(Json(linhas.into_iter().map(convert).collect()))
}

/// GET /charges/{id}/qr
///
/// Só PENDING e CANCELED. Um QR de cobrança já recebida levaria alguém a pagar
/// de novo — o pior tipo de erro numa cobrança.
pub async fn charge_qr(
    State(state): State<AppState>,
    auth: crate::auth::AuthUser,
    Path(id): Path<Uuid>,
) -> AppResult<Json<QrComLink>> {
    let wallet = wallet_ativa(&state, auth.user_id()).await?;
    let charge = buscar(&state, id, wallet).await?;

    if charge.status == "RECEIVED" {
        return Err(AppError::Conflict(
            "cobrança já recebida; QR não deve ser exibido".into(),
        ));
    }

    let token = token_do_qr(&state, id, wallet).await?;
    Ok(Json(QrComLink {
        link: link_publico(&state, &token),
        qr: DemoPaymentProvider.qr_payload(&token),
    }))
}

/// QR do app **mais** o link https que qualquer pessoa abre no navegador.
/// O `payload` continua sendo deep link `kavelipay://` (a spec proíbe fingir
/// BR Code/PIX); o `link` é a página de pagamento pública.
#[derive(Serialize)]
pub struct QrComLink {
    #[serde(flatten)]
    pub qr: PaymentPayload,
    pub link: String,
}

fn link_publico(state: &AppState, token: &str) -> String {
    format!("{}/cobranca/{token}/pagar", state.public_base_url)
}

/// Lê o token de compartilhamento da cobrança. Só o dono chega aqui: o id vem
/// da URL de uma rota autenticada e `buscar()` já filtrou por carteira.
async fn token_do_qr(state: &AppState, id: Uuid, wallet: Uuid) -> AppResult<String> {
    sqlx::query_scalar::<_, String>(
        "SELECT share_token FROM charges WHERE id = $1 AND wallet_id = $2",
    )
    .bind(id)
    .bind(wallet)
    .fetch_one(&state.db)
    .await
    .map_err(AppError::from)
}

/// O que quem recebeu o link vê. Não é a cobrança inteira: descrição, valor,
/// status e quem cobra são o suficiente para entender o pedido.
#[derive(Serialize)]
pub struct CobrancaPublica {
    pub description: String,
    pub amount: Money,
    pub currency: String,
    /// PENDING | RECEIVED | CANCELED.
    pub status: String,
    pub due_date: Option<chrono::NaiveDate>,
    /// Nome de quem cobra, se preenchido no perfil. Sem nome o app mostra só
    /// "Cobrança" — melhor que inventar identificação.
    pub cobrador: Option<String>,
}

/// GET /cobranca/{token} — **pública**, sem sessão.
///
/// É o endereço que o QR da cobrança carrega. O token é segredo de 128 bits
/// gerado pelo banco: quem recebeu o link vê a cobrança; quem não recebeu não
/// vê nada. Token malformado e token inexistente devolvem o **mesmo** 404 —
/// diferenciar os dois transformaria a rota num oráculo para adivinhar tokens.
///
/// A resposta não inclui wallet, id da cobrança, nome do devedor nem
/// histórico: o link é público e não leva a carteira inteira junto. O valor
/// vem daqui, nunca do link — é a fronteira de confiança da cobrança.
pub async fn cobranca_publica(
    State(state): State<AppState>,
    Path(token): Path<String>,
) -> AppResult<Json<CobrancaPublica>> {
    let c = por_token(&state, &token).await?;
    Ok(Json(CobrancaPublica {
        description: c.description,
        amount: Money::new(c.amount),
        currency: c.currency,
        status: c.status,
        due_date: c.due_date,
        cobrador: c.cobrador,
    }))
}

/// Cobrança vista pelo link público. O `id` fica fora da resposta JSON — só a
/// página precisa dele para gerar a preferência.
struct Publica {
    id: Uuid,
    /// Quem recebe. O token do Mercado Pago dele é o que cria a preferência —
    /// dinheiro de terceiro não passa pela conta da aplicação.
    dono: Uuid,
    description: String,
    amount: Decimal,
    currency: String,
    status: String,
    due_date: Option<chrono::NaiveDate>,
    cobrador: Option<String>,
    /// Chave Pix de quem cobra: sem ela a página não tem como receber nada
    /// quando o Mercado Pago não está conectado.
    pix_chave: Option<String>,
}

/// Token de 128 bits gerado pelo banco: 32 hex. Malformado e inexistente dão o
/// mesmo 404 — diferenciar tornaria a rota um oráculo para adivinhar tokens.
fn normalizar_token(token: &str) -> AppResult<String> {
    let token = token.trim().to_ascii_lowercase();
    if token.len() != 32 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(AppError::NaoEncontrado("Cobrança não encontrada.".into()));
    }
    Ok(token)
}

async fn por_token(state: &AppState, token: &str) -> AppResult<Publica> {
    let token = normalizar_token(token)?;
    let row = sqlx::query_as::<_, (
        Uuid,
        String,
        Decimal,
        String,
        String,
        Option<chrono::NaiveDate>,
        Option<String>,
        Uuid,
        Option<String>,
    )>(
        "SELECT c.id, c.description, c.amount, c.currency, c.status, c.due_date,
                u.display_name, w.user_id, u.pix_chave
           FROM charges c
           JOIN wallets w ON w.id = c.wallet_id
           JOIN users u ON u.id = w.user_id
          WHERE c.share_token = $1 AND w.status = 'ACTIVE'",
    )
    .bind(&token)
    .fetch_optional(&state.db)
    .await?
    .ok_or(AppError::NaoEncontrado("Cobrança não encontrada.".into()))?;

    Ok(Publica {
        id: row.0,
        dono: row.7,
        description: row.1,
        amount: row.2,
        currency: row.3,
        status: row.4,
        due_date: row.5,
        cobrador: row.6.filter(|n| !n.trim().is_empty()),
        pix_chave: row.8.filter(|c| !c.trim().is_empty()),
    })
}

/// Escapa texto de usuário antes de entrar no HTML. A descrição da cobrança é
/// livre, então sem isso o link público viraria XSS refletido.
pub(crate) fn escapar(texto: &str) -> String {
    texto
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// Esqueleto da página pública. Cobrança e parte de divisão mostram a mesma
/// coisa para quem paga — valor, do que é, de quem — então o HTML mora aqui.
pub(crate) fn pagina(
    titulo: &str,
    valor: Decimal,
    descricao: &str,
    cobrador: Option<&str>,
    nota: &str,
    acao: &str,
) -> Html<String> {
    let quem = match cobrador.filter(|n| !n.trim().is_empty()) {
        Some(n) => format!("<p class=\"quem\">Cobrança de {}</p>", escapar(n)),
        None => String::new(),
    };

    Html(format!(
        r#"<!doctype html>
<html lang="pt-BR"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>{titulo} · KaveliPay</title>
<link rel="icon" href="data:,">
<style>
:root{{color-scheme:light dark}}
body{{margin:0;min-height:100vh;display:flex;align-items:center;justify-content:center;
background:#f5f5f7;font-family:system-ui,-apple-system,Segoe UI,Roboto,sans-serif;color:#111}}
main{{background:#fff;border-radius:20px;padding:32px 24px;max-width:380px;width:100%;
box-shadow:0 8px 30px rgba(0,0,0,.08);text-align:center}}
h1{{font-size:16px;font-weight:600;color:#666;margin:0 0 4px}}
.valor{{font-size:40px;font-weight:700;margin:8px 0 4px;letter-spacing:-1px}}
.desc{{font-size:17px;margin:0 0 20px}}
.quem,.pe{{font-size:14px;color:#666;margin:6px 0}}
.aviso{{margin-top:20px;padding:14px;border-radius:12px;background:#fff4e5;color:#8a5300;font-size:15px}}
.aviso.ok{{background:#e8f6ee;color:#1a6b3c}}
.pix{{margin-top:18px;padding:14px;border-radius:12px;background:#f3f0ff;text-align:left}}
.pix p{{margin:0 0 6px;font-size:14px;color:#4a4a55}}
.pix code{{display:block;font-size:14px;word-break:break-all;background:#fff;
padding:10px;border-radius:8px;border:1px solid #e3ddf7;user-select:all}}
button{{width:100%;margin-top:20px;padding:16px;border:0;border-radius:14px;background:#7b2ff7;
color:#fff;font-size:17px;font-weight:600;cursor:pointer}}
.rodape{{margin-top:22px;font-size:12px;color:#999}}
@media(prefers-color-scheme:dark){{body{{background:#0e0e10;color:#f2f2f2}}
main{{background:#1b1b1f;box-shadow:none}}.aviso{{background:#3a2b12;color:#f0c27a}}
.aviso.ok{{background:#15301f;color:#8fdcae}}
.pix{{background:#241f38}}.pix p{{color:#bdb6cf}}
.pix code{{background:#15131f;border-color:#3a3355;color:#f2f2f2}}}}
</style></head>
<body><main>
<h1>{titulo}</h1>
<p class="valor">R$ {valor}</p>
<p class="desc">{desc}</p>
{quem}{nota}
{acao}
<p class="rodape">KaveliPay · não é banco, não guarda dinheiro</p>
</main></body></html>"#,
        titulo = escapar(titulo),
        valor = format!("{:.2}", valor).replace('.', ","),
        desc = escapar(descricao),
        quem = quem,
        nota = nota,
        acao = acao,
    ))
}

/// Página de pagamento com Payment Brick (mesma tela do Premium): o
/// Checkout Pro hospedado recusava a finalização ("revise o método de
/// pagamento") para qualquer meio. O Brick roda aqui dentro e o POST cria o
/// pagamento direto na conta de quem cobra; o webhook confirma depois.
const PAGINA_BRICK: &str = r#"<!doctype html>
<html lang="pt-BR"><head><meta charset="utf-8">
<link rel="icon" href="data:,">
<meta name="viewport" content="width=device-width,initial-scale=1,maximum-scale=1">
<title>__TITULO__ · KaveliPay</title>
<script src="https://sdk.mercadopago.com/js/v2"></script>
<style>
:root{color-scheme:light dark}
body{margin:0;min-height:100vh;background:#f5f5f7;
font-family:system-ui,-apple-system,Segoe UI,Roboto,sans-serif;color:#111}
main{background:#fff;max-width:440px;margin:0 auto;min-height:100vh;padding:24px 20px 32px;
box-sizing:border-box}
h1{font-size:15px;font-weight:600;color:#666;margin:0 0 4px;text-align:center}
.valor{font-size:34px;font-weight:700;margin:6px 0 2px;letter-spacing:-1px;text-align:center}
.desc{font-size:15px;color:#666;margin:0 0 20px;text-align:center}
#ok{margin-top:24px;padding:16px;border-radius:14px;background:#e8f6ee;color:#1a6b3c;text-align:center}
#ok p{margin:0 0 14px;font-size:15px}
#pix{margin-top:8px;text-align:center}
#pix img{width:220px;height:220px;display:block;margin:12px auto}
#pix code{display:block;margin:10px 0;padding:12px;border-radius:10px;background:#f5f5f7;
color:#333;font-size:12px;word-break:break-all;text-align:left}
#pix .copiar{width:100%;padding:13px;border:0;border-radius:12px;background:#eee;color:#111;
font-weight:600;font-size:14px;cursor:pointer}
#pix a{color:#7b2ff7}
.rodape{margin-top:22px;font-size:12px;color:#999;text-align:center}
@media(prefers-color-scheme:dark){body{background:#0e0e10;color:#f2f2f2}
main{background:#111114}#ok{background:#15301f;color:#8fdcae}
#pix code{background:#1c1c1f;color:#ddd}#pix .copiar{background:#222;color:#f2f2f2}}
</style></head><body><main>
<h1>__TITULO__</h1>
<p class="valor">R$ __VALOR__</p>
<p class="desc">__DESC__</p>
<div id="brick"></div>
<div id="pix" hidden>
<p class="desc">Escaneie o QR ou copie o código Pix. Assim que o Mercado Pago confirmar, o recebimento é registrado automaticamente.</p>
<img id="pix-qr" alt="QR Code Pix">
<code id="pix-code"></code>
<button type="button" class="copiar" id="pix-copiar">Copiar código Pix</button>
<p class="rodape"><a href='#' id="pix-ja">Já paguei</a></p>
</div>
<div id="ok" hidden>
<p>Pagamento confirmado.</p>
</div>
<p class="rodape">Pagamento processado pelo Mercado Pago.</p>
</main>
<script>
function mostrarPix(j) {
  var d = (j.point_of_interaction && j.point_of_interaction.transaction_data) || {};
  if (!d.qr_code && !d.qr_code_base64) return;
  var img = document.getElementById("pix-qr");
  if (d.qr_code_base64) {
    img.src = d.qr_code_base64.indexOf("data:") === 0
      ? d.qr_code_base64
      : "data:image/png;base64," + d.qr_code_base64;
    img.style.display = "block";
  } else {
    img.style.display = "none";
  }
  document.getElementById("pix-code").textContent = d.qr_code || "";
  document.getElementById("brick").hidden = true;
  document.getElementById("pix").hidden = false;
}
const mp = new MercadoPago("__CHAVE__", {locale: "pt-BR"});
mp.bricks().create("payment", "brick", {
  initialization: {amount: __VALOR_NUM__},
  customization: {paymentMethods: {creditCard: "all", debitCard: "all", bankTransfer: "all"}},
  callbacks: {
    onReady: function () {},
    onError: function () {
      document.getElementById("brick").innerHTML =
        '<p style="text-align:center;padding:24px 0">Não deu para carregar o pagamento. Feche e tente de novo.</p>';
    },
    onSubmit: function (dados) {
      return fetch("__PAGAR__", {
        method: "POST",
        headers: {"Content-Type": "application/json"},
        body: JSON.stringify(dados.formData),
      }).then(function (r) {
        return r.json().then(function (j) {
          if (!r.ok) throw new Error(j.erro || "Não deu para pagar agora.");
          if (j.status === "approved") {
            document.getElementById("brick").hidden = true;
            document.getElementById("ok").hidden = false;
          } else if (j.status === "pending") {
            mostrarPix(j);
          }
          return j;
        });
      });
    },
  },
});
document.getElementById("pix-copiar").onclick = function () {
  var el = document.getElementById("pix-code");
  if (navigator.clipboard && navigator.clipboard.writeText) {
    navigator.clipboard.writeText(el.textContent);
  } else {
    var r = document.createRange();
    r.selectNodeContents(el);
    var s = window.getSelection();
    s.removeAllRanges();
    s.addRange(r);
  }
  this.textContent = "Código copiado";
};
document.getElementById("pix-ja").onclick = function (e) { e.preventDefault(); location.reload(); };
</script></body></html>"#;

/// Página Brick parametrizável: usada pela cobrança e pela cota de divisão.
pub(crate) fn pagina_brick(
    titulo: &str,
    valor: Decimal,
    descricao: &str,
    pagar_url: &str,
    chave: &str,
) -> Html<String> {
    Html(
        PAGINA_BRICK
            .replace("__TITULO__", &escapar(titulo))
            .replace("__VALOR__", &format!("{:.2}", valor).replace('.', ","))
            .replace("__DESC__", &escapar(descricao))
            .replace("__VALOR_NUM__", &valor.to_string())
            .replace(
                "__CHAVE__",
                &chave.replace('\\', "\\\\").replace('"', "\\\""),
            )
            .replace("__PAGAR__", &pagar_url.replace('\\', "\\\\").replace('"', "\\\""))
            .to_string(),
    )
}

/// GET /cobranca/{token}/pagar — página pública de pagamento.
///
/// É o endereço que se manda por WhatsApp: abre no navegador, sem app e sem
/// conta. O botão só cria a preferência do Checkout Pro e manda para o Mercado
/// Pago; quem confirma o recebimento continua sendo o webhook.
pub async fn pagina_pagamento(
    State(state): State<AppState>,
    Path(token): Path<String>,
) -> AppResult<Html<String>> {
    let c = por_token(&state, &token).await?;

    let conectada = crate::routes::mp_conta::conectada(&state, c.dono).await;

    // Brick na própria página (mesmo caminho do Premium): o Checkout Pro
    // hospedado recusava a finalização ("revise o método de pagamento") para
    // qualquer meio. A confirmação continua vindo do webhook.
    if c.status == "PENDING" && conectada {
        return match state.mp.public_key() {
            Some(chave) => Ok(pagina_brick(
                "COBRANÇA",
                c.amount,
                &c.description,
                &format!("/cobranca/{token}/pagar"),
                chave,
            )),
            None => Ok(pagina(
                "COBRANÇA",
                c.amount,
                &c.description,
                c.cobrador.as_deref(),
                "",
                "<p class=\"aviso\">Não deu para carregar o pagamento. Tente de novo em instantes.</p>",
            )),
        };
    }

    let acao = if c.status == "PENDING" && !conectada {
        "<p class=\"aviso\">Quem cobrou ainda não conectou a conta do Mercado Pago. \
         Peça o Pix direto ou avise que o link volta a funcionar depois da conexão.</p>"
    } else if c.status == "PENDING" {
        "<p class=\"aviso\">Não deu para carregar o pagamento. Tente de novo em instantes.</p>"
    } else {
        // Reabrir o link de uma cobrança já resolvida não deve oferecer pagamento
        // de novo — o pior erro possível numa cobrança é cobrar duas vezes.
        match c.status.as_str() {
            "RECEIVED" => "<p class=\"aviso ok\">Esta cobrança já foi paga.</p>",
            _ => "<p class=\"aviso\">Esta cobrança foi cancelada.</p>",
        }
    };

    // Pix direto: é o único caminho quando o Mercado Pago não está conectado,
    // e continua válido quando está. A chave é do usuário, não da cobrança.
    let pix = match (c.status.as_str(), c.pix_chave.as_deref()) {
        ("PENDING", Some(chave)) => format!(
            "<div class=\"pix\"><p>Pix de {}</p><code>{}</code>\
             <p>Copie a chave e pague pelo app do seu banco. \
             Quem cobrou confirma o recebimento aqui no app.</p></div>",
            escapar(c.cobrador.as_deref().unwrap_or("quem cobrou")),
            escapar(chave),
        ),
        _ => String::new(),
    };

    let nota = match c.due_date {
        Some(d) => format!("<p class=\"pe\">Vence em {}</p>", d.format("%d/%m/%Y")),
        None => String::new(),
    };

    Ok(pagina(
        "COBRANÇA",
        c.amount,
        &c.description,
        c.cobrador.as_deref(),
        &nota,
        &format!("{pix}{acao}"),
    ))
}

/// POST /cobranca/{token}/pagar — cria o pagamento do Brick na conta do dono.
/// Público: quem paga não tem conta nem sessão. O valor, a descrição, a
/// referência e a comissão vêm do banco, nunca do formulário.
pub async fn pagar_pela_pagina(
    State(state): State<AppState>,
    Path(token): Path<String>,
    Json(mut corpo): Json<serde_json::Value>,
) -> AppResult<Json<serde_json::Value>> {
    let token = normalizar_token(&token)?;
    let c = por_token(&state, &token).await?;
    if c.status != "PENDING" {
        return Err(AppError::Conflict(
            "esta cobrança já foi paga ou cancelada".to_string(),
        ));
    }

    // Sem token do dono, o pagamento cairia no token da aplicação e o
    // dinheiro do usuário entraria na conta do KaveliPay — o oposto da
    // fronteira "não custodia dinheiro".
    let Some(dono) = crate::routes::mp_conta::token_do_dono(&state, c.dono).await? else {
        return Err(AppError::Validation(
            "Quem cobrou ainda não conectou a conta do Mercado Pago.".to_string(),
        ));
    };

    // Pix já criado numa tentativa anterior: devolve o mesmo pagamento (com
    // o QR) em vez de criar outro — dois Pix pendentes pagáveis cobrariam 2x.
    let existente = sqlx::query_scalar::<_, Option<String>>(
        "SELECT mp_payment_id FROM charges WHERE id = $1",
    )
    .bind(c.id)
    .fetch_one(&state.db)
    .await?;
    if let Some(pid) = existente {
        return Ok(Json(state.mp.pagamento_bruto(&pid, Some(&dono)).await?));
    }

    // Fronteira de confiança: o aparelho manda o meio de pagamento, nunca o
    // preço nem a quem o dinheiro se refere.
    corpo["transaction_amount"] = serde_json::json!(
        c.amount
            .to_string()
            .parse::<f64>()
            .map_err(|e| AppError::InvalidAmount(format!("valor inválido: {e}")))?
    );
    corpo["description"] = serde_json::json!(c.description);
    corpo["external_reference"] = serde_json::json!(c.id.to_string());
    let taxa = crate::mercadopago::taxa_da_transacao(c.amount);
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
        sqlx::query(
            "UPDATE charges SET mp_payment_id = $2, updated_at = now()
              WHERE id = $1 AND mp_payment_id IS NULL",
        )
        .bind(c.id)
        .bind(&pagamento_id)
        .execute(&state.db)
        .await?;
    }

    Ok(Json(pago))
}

/// POST /charges/{id}/receive
///
/// Registra que a cobrança foi recebida. **Isto não confirma um pagamento** —
/// o usuário está declareando que recebeu, exatamente como no `bills/{id}/pay`.
/// Não há integração, webhook ou polling: nada no sistema pode confirmar por
/// conta própria, e é por isso que `DemoPaymentProvider::moves_real_money()`
/// é `false`.
pub async fn receive_charge(
    State(state): State<AppState>,
    auth: crate::auth::AuthUser,
    Path(id): Path<Uuid>,
) -> AppResult<Json<ChargeResponse>> {
    let wallet = wallet_ativa(&state, auth.user_id()).await?;

    let mut tx = state.db.begin().await?;

    // FOR UPDATE serializa dois recebimentos concorrentes — o segundo espera
    // o COMMIT do primeiro, enxerga RECEIVED e é recusado antes de postar.
    let pendente = sqlx::query_as::<_, (String, Decimal, String)>(
        "SELECT status, amount, description
           FROM charges
          WHERE id = $1 AND wallet_id = $2
          FOR UPDATE",
    )
    .bind(id)
    .bind(wallet)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(AppError::NaoEncontrado("Cobrança não encontrada.".into()))?;

    let (status, amount, description) = pendente;
    if status != "PENDING" {
        return Err(AppError::Conflict(format!(
            "cobrança já está {}; só PENDING pode ser recebida",
            status
        )));
    }

    let transaction_id = ledger::postar_em_com_categoria(
        &mut tx,
        wallet,
        TransactionType::ChargeReceived,
        Money::new(amount),
        Some(&format!("Recebimento: {}", description)),
        Some(serde_json::json!({ "charge_id": id })),
        None,
        Some(auth.user_id()),
    )
    .await?;

    let rows = sqlx::query(
        "UPDATE charges
            SET status = 'RECEIVED', received_at = now(),
                received_transaction_id = $3, updated_at = now()
          WHERE id = $1 AND wallet_id = $2 AND status = 'PENDING'",
    )
    .bind(id)
    .bind(wallet)
    .bind(transaction_id)
    .execute(&mut *tx)
    .await?;

    if rows.rows_affected() == 0 {
        // Corrida defensiva: desfaz TUDO — o ledger não pode ficar com crédito
        // órfão de uma cobrança não marcada como recebida.
        tracing::warn!(charge_id = %id, "recebimento concorrente; transação desfeita");
        tx.rollback().await?;
        return Err(AppError::Conflict("cobrança já foi recebida".into()));
    }

    tx.commit().await?;

    buscar(&state, id, wallet).await.map(Json)
}

/// DELETE /charges/{id} — cancela. Só PENDING.
pub async fn cancel_charge(
    State(state): State<AppState>,
    auth: crate::auth::AuthUser,
    Path(id): Path<Uuid>,
) -> AppResult<Json<ChargeResponse>> {
    let wallet = wallet_ativa(&state, auth.user_id()).await?;

    let rows = sqlx::query(
        "UPDATE charges SET status = 'CANCELED', updated_at = now()
          WHERE id = $1 AND wallet_id = $2 AND status = 'PENDING'",
    )
    .bind(id)
    .bind(wallet)
    .execute(&state.db)
    .await?;

    if rows.rows_affected() == 0 {
        return Err(AppError::Conflict("cobrança não está pendente".into()));
    }

    buscar(&state, id, wallet).await.map(Json)
}

// ── helpers ──────────────────────────────────────────────────────────────────

type ChargeRow = (
    Uuid,
    String,
    rust_decimal::Decimal,
    String,
    Option<String>,
    Option<chrono::NaiveDate>,
    String,
    Option<chrono::DateTime<chrono::Utc>>,
    chrono::DateTime<chrono::Utc>,
);

async fn buscar(state: &AppState, id: Uuid, wallet: Uuid) -> AppResult<ChargeResponse> {
    let row = sqlx::query_as::<_, ChargeRow>(
        "SELECT id, description, amount, currency, debtor_name, due_date,
                status, received_at, created_at
           FROM charges WHERE id = $1 AND wallet_id = $2",
    )
    .bind(id)
    .bind(wallet)
    .fetch_optional(&state.db)
    .await?
    .ok_or(AppError::NaoEncontrado("Cobrança não encontrada.".into()))?;

    Ok(convert(row))
}

fn convert(r: ChargeRow) -> ChargeResponse {
    ChargeResponse {
        id: r.0,
        description: r.1,
        amount: Money::new(r.2),
        currency: r.3,
        debtor_name: r.4,
        due_date: r.5,
        status: r.6,
        received_at: r.7,
        created_at: r.8,
    }
}
/// Resposta de `POST /charges/{id}/pagamento`.
#[derive(Serialize)]
pub struct LinkPagamento {
    pub preference_id: String,
    /// Página do Checkout Pro. O app abre no navegador externo.
    pub init_point: String,
}

/// POST /charges/{id}/pagamento — cria o link do Checkout Pro.
///
/// Isto NÃO marca nada como pago: só gera a página de pagamento. A confirmação
/// vem do webhook, que lê o status na API do Mercado Pago. Um botão que
/// marcasse "recebido" aqui seria exatamente o "fingir pagamento" que a spec
/// proíbe.
pub async fn link_pagamento(
    State(state): State<AppState>,
    auth: crate::auth::AuthUser,
    Path(id): Path<Uuid>,
) -> AppResult<Json<LinkPagamento>> {
    let wallet = wallet_ativa(&state, auth.user_id()).await?;

    let linha = sqlx::query_as::<_, (String, Decimal, String, String, Option<String>)>(
        "SELECT status, amount, description, currency, share_token
           FROM charges WHERE id = $1 AND wallet_id = $2",
    )
    .bind(id)
    .bind(wallet)
    .fetch_optional(&state.db)
    .await?
    .ok_or(AppError::NaoEncontrado("Cobrança não encontrada.".into()))?;

    let (status, _amount, _description, _currency, share_token) = linha;
    if status != "PENDING" {
        return Err(AppError::Conflict(format!(
            "cobrança já está {status}; só PENDING pode ser paga"
        )));
    }
    // Toda cobrança nasce com token (migration 0010); sem ele não há link de
    // volta para o app, então é erro de dado, não do usuário.
    let token = share_token
        .ok_or_else(|| AppError::Internal(anyhow::anyhow!("cobrança {id} sem share_token")))?;

    // Sem conta conectada não há para onde mandar o dinheiro: pedir a
    // conexão é melhor que cobrar na conta errada.
    let _dono = crate::routes::mp_conta::token_do_dono(&state, auth.user_id())
        .await?
        .ok_or_else(|| {
            AppError::Validation(
                "conecte sua conta do Mercado Pago para receber por link".to_string(),
            )
        })?;

    Ok(Json(LinkPagamento {
        preference_id: String::new(),
        init_point: format!(
            "{}/cobranca/{token}/pagar",
            state.public_base_url
        ),
    }))
}

/// POST /webhooks/mercadopago — o Mercado Pago avisa que o pagamento mudou.
///
/// Público (o Mercado Pago é quem chama, não tem sessão). A confiança NÃO vem
/// do corpo: qualquer um pode postar `{"type":"payment","data":{"id":"1"}}`.
/// Vem de consultar o pagamento na API deles com o nosso token — só pagamento
/// que existe lá, `approved`, apontando para uma cobrança nossa, credita.
///
/// Sempre 200 quando não há o que fazer: status != 200 faz o Mercado Pago
/// reenviar a mesma notificação por horas.
pub async fn webhook(
    State(state): State<AppState>,
    cabecalhos: HeaderMap,
    Json(corpo): Json<serde_json::Value>,
) -> AppResult<StatusCode> {
    // Defesa extra contra abuso: se o segredo estiver configurado, a
    // notificação precisa vir assinada (`x-signature` HMAC do MP). Sem
    // segredo, o comportamento é o de sempre — a trava real continua sendo
    // rebuscar o pagamento na API do MP logo abaixo.
    if let Some(segredo) = state.mp_webhook_secret.as_deref() {
        let data_id = corpo.pointer("/data/id").and_then(|v| v.as_str()).unwrap_or_default();
        let request_id = cabecalhos.get("x-request-id").and_then(|v| v.to_str().ok()).unwrap_or_default();
        let assinatura = cabecalhos.get("x-signature").and_then(|v| v.to_str().ok()).unwrap_or_default();
        if !crate::mercadopago::validar_assinatura(segredo, data_id, request_id, assinatura) {
            return Err(AppError::Unauthorized);
        }
    }
    if corpo.get("type").and_then(|v| v.as_str()) != Some("payment") {
        return Ok(StatusCode::OK);
    }
    let Some(pagamento_id) = corpo.pointer("/data/id").and_then(|v| v.as_str()) else {
        return Ok(StatusCode::OK);
    };

    // O pagamento pode estar na conta do vendedor que conectou o Mercado
    // Pago; consultar com a credencial errada dá 404 e a cobrança nunca
    // confirmaria. O `user_id` do corpo diz de quem é.
    let token_dono = match corpo.get("user_id").and_then(|v| v.as_i64()) {
        Some(mp_user) => match crate::routes::mp_conta::dono_por_mp_user(&state, mp_user).await {
            Some(dono) => crate::routes::mp_conta::token_do_dono(&state, dono).await?,
            None => None,
        },
        None => None,
    };

    let pagamento = state.mp.pagamento(pagamento_id, token_dono.as_deref()).await?;
    let referencia = pagamento.external_reference.as_deref().unwrap_or_default();

    // Estorno/chargeback da assinatura: dinheiro devolvido não compra acesso.
    // Só o premium — cobrança entre usuários estornada não tem tratamento (o
    // ledger registrou o recebimento que o dono afirmou; desfazer exigiria
    // lançamento de estorno, que a spec não define).
    if referencia.starts_with("plano:")
        && matches!(
            pagamento.status.as_str(),
            "refunded" | "charged_back" | "cancelled"
        )
    {
        if let Err(e) = crate::routes::billing::estornar_assinatura(&state.db, pagamento_id).await {
            tracing::warn!(%pagamento_id, "premium: falha ao revogar no estorno: {e}");
        }
        return Ok(StatusCode::OK);
    }

    if pagamento.status != "approved" {
        return Ok(StatusCode::OK);
    }

    // Cota de divisão (`parte:<uuid>`): mesma confiança da cobrança — quem
    // confirma é a consulta ao Mercado Pago, não o clique do dono.
    if let Some(resto) = referencia.strip_prefix("parte:") {
        let Ok(parte_id) = resto.parse::<Uuid>() else {
            return Ok(StatusCode::OK);
        };
        let mut tx = state.db.begin().await?;
        let linha = sqlx::query_as::<_, (
            String,
            Decimal,
            bool,
            Uuid,
            Uuid,
            Option<String>,
            Uuid,
            String,
        )>(
            "SELECT p.participant_name, p.owed_amount, p.settled_at IS NOT NULL,
                    p.split_id, w.id, p.mp_payment_id, w.user_id, w.status
               FROM expense_split_parts p
               JOIN expense_splits s ON s.id = p.split_id
               JOIN wallets w ON w.id = s.wallet_id
              WHERE p.id = $1
              FOR UPDATE OF p",
        )
        .bind(parte_id)
        .fetch_optional(&mut *tx)
        .await?;

        let Some((nome, valor, quitada, split_id, wallet, ja_pago, user_id, status)) = linha else {
            return Ok(StatusCode::OK);
        };
        if quitada || ja_pago.as_deref().is_some_and(|ja| ja != pagamento_id) {
            return Ok(StatusCode::OK);
        }

        // Carteira fechada (conta eliminada) não recebe: quitar creditaria um
        // ledger que ninguém mais acessa e esconderia dinheiro do pagador.
        if status != "ACTIVE" {
            tracing::warn!(%parte_id, "split: pagamento para carteira {status}; ignorado");
            return Ok(StatusCode::OK);
        }

        // `quitar_parte` credita `owed_amount`, não o valor pago: sem esta
        // conferência, um pagamento de R$ 0,01 quitaria uma cota de R$ 500.
        if !valor_confere(pagamento.transaction_amount, valor) {
            tracing::warn!(
                %parte_id,
                pago = ?pagamento.transaction_amount,
                %valor,
                "split: valor pago não confere com a cota; não quita"
            );
            return Ok(StatusCode::OK);
        }

        // Conflito aqui é corrida com outra quitação: o ledger já foi desfeito
        // pelo rollback, e responder 200 evita o MP reenviar por horas.
        if crate::routes::splits::quitar_parte(
            &mut tx,
            wallet,
            split_id,
            parte_id,
            &nome,
            valor,
            user_id,
            Some(pagamento_id),
        )
        .await
        .is_err()
        {
            tx.rollback().await?;
            return Ok(StatusCode::OK);
        }

        tx.commit().await?;
        return Ok(StatusCode::OK);
    }

    // Premium (`plano:<checkout>`): a compra é receita do KaveliPay, não do
    // usuário — ativa o período e nunca toca o ledger da carteira.
    if let Some(resto) = referencia.strip_prefix("plano:") {
        let Ok(checkout_id) = resto.parse::<Uuid>() else {
            return Ok(StatusCode::OK);
        };
        let linha = sqlx::query_as::<_, (Uuid, String, bool)>(
            "SELECT user_id, plano, concluido_em IS NOT NULL
               FROM premium_checkouts WHERE id = $1",
        )
        .bind(checkout_id)
        .fetch_optional(&state.db)
        .await?;

        if let Some((user_id, plano, concluido)) = linha {
            if !concluido {
                if let Err(e) = crate::routes::billing::concluir_checkout(
                    &state.db,
                    checkout_id,
                    user_id,
                    &plano,
                    pagamento_id,
                )
                .await
                {
                    tracing::warn!(%checkout_id, "premium: falha ao ativar pelo webhook: {e}");
                }
            }
        }
        return Ok(StatusCode::OK);
    }

    let Ok(charge_id) = referencia.parse::<Uuid>() else {
        return Ok(StatusCode::OK);
    };

    let mut tx = state.db.begin().await?;
    // FOR UPDATE OF c: dois webhooks do mesmo pagamento não postam duas vezes.
    let linha = sqlx::query_as::<_, (String, Decimal, String, Uuid, Uuid, Option<String>, String)>(
        "SELECT c.status, c.amount, c.description, c.wallet_id, w.user_id, c.mp_payment_id,
                w.status
           FROM charges c
           JOIN wallets w ON w.id = c.wallet_id
          WHERE c.id = $1
          FOR UPDATE OF c",
    )
    .bind(charge_id)
    .fetch_optional(&mut *tx)
    .await?;

    let Some((status, amount, description, wallet, user_id, ja_pago, wallet_status)) = linha else {
        return Ok(StatusCode::OK);
    };
    if status != "PENDING" || ja_pago.as_deref().is_some_and(|ja| ja != pagamento_id) {
        return Ok(StatusCode::OK);
    }

    // Carteira fechada (conta eliminada) não recebe — inclusive pagamento feito
    // antes da exclusão que chega pelo webhook depois.
    if wallet_status != "ACTIVE" {
        tracing::warn!(%charge_id, "cobrança: pagamento para carteira {wallet_status}; ignorado");
        return Ok(StatusCode::OK);
    }

    // O valor creditado é `charges.amount`, não o que o MP diz ter pago: sem
    // esta conferência, um pagamento de R$ 0,01 marcaria como recebida uma
    // cobrança de R$ 500. Coletor e moeda já vêm travados pela preferência
    // (criada com o token do dono e `unit_price` da cobrança).
    if !valor_confere(pagamento.transaction_amount, amount) {
        tracing::warn!(
            %charge_id,
            pago = ?pagamento.transaction_amount,
            %amount,
            "cobrança: valor pago não confere com a cobrança; não credita"
        );
        return Ok(StatusCode::OK);
    }

    let transaction_id = ledger::postar_em_com_categoria(
        &mut tx,
        wallet,
        TransactionType::ChargeReceived,
        Money::new(amount),
        Some(&format!("Recebimento: {description}")),
        Some(serde_json::json!({ "charge_id": charge_id, "mp_payment_id": pagamento_id })),
        None,
        Some(user_id),
    )
    .await?;

    let rows = sqlx::query(
        "UPDATE charges
            SET status = 'RECEIVED', received_at = now(), received_transaction_id = $3,
                mp_payment_id = $4, updated_at = now()
          WHERE id = $1 AND wallet_id = $2 AND status = 'PENDING'",
    )
    .bind(charge_id)
    .bind(wallet)
    .bind(transaction_id)
    .bind(pagamento_id)
    .execute(&mut *tx)
    .await?;

    if rows.rows_affected() == 0 {
        tx.rollback().await?;
        return Ok(StatusCode::OK);
    }

    tx.commit().await?;
    Ok(StatusCode::OK)
}

#[cfg(test)]
mod testes {
    use super::*;

    fn limites() -> LimitesCobranca {
        LimitesCobranca {
            teto: Decimal::new(1000, 0),
            teto_dia: Decimal::new(2000, 0),
            teto_novo: Decimal::new(200, 0),
        }
    }

    #[test]
    fn valor_pago_tem_que_conferir_com_o_cobrado() {
        let pedido = Decimal::new(50000, 2); // 500,00
        assert!(valor_confere(Some(pedido), pedido));
        // Centavo a menos já não quita: o crédito é do valor pedido.
        assert!(!valor_confere(Some(Decimal::new(1, 2)), pedido));
        // Campo ausente não bloqueia pagamento legítimo.
        assert!(valor_confere(None, pedido));
    }

    #[test]
    fn recusa_acima_do_teto_por_cobranca() {
        let l = limites();
        assert!(checar_limites(&l, Decimal::new(1000, 0), Decimal::ZERO, 0, false).is_ok());
        assert!(checar_limites(&l, Decimal::new(1001, 0), Decimal::ZERO, 0, false).is_err());
    }

    #[test]
    fn conta_nova_tem_teto_diario_menor() {
        let l = limites();
        let ja_cobrado = Decimal::new(150, 0);
        // 150 + 60 = 210 passa dos 200 da conta nova e não dos 2000 da antiga.
        assert!(checar_limites(&l, Decimal::new(60, 0), ja_cobrado, 0, true).is_err());
        assert!(checar_limites(&l, Decimal::new(60, 0), ja_cobrado, 0, false).is_ok());
    }

    #[test]
    fn recusa_com_a_carteira_cheia_de_pendentes() {
        let l = limites();
        assert!(checar_limites(&l, Decimal::new(10, 0), Decimal::ZERO, PENDENTES_MAX, false).is_err());
        assert!(
            checar_limites(&l, Decimal::new(10, 0), Decimal::ZERO, PENDENTES_MAX - 1, false).is_ok()
        );
    }
}
