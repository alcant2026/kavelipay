//! Cliente da API do Mercado Pago (Checkout Pro).
//!
//! **Fronteira:** quem processa o pagamento é o Mercado Pago, na conta do
//! próprio dono do app. O KaveliPay não custodia dinheiro: cria a preferência
//! de pagamento, e no webhook LÊ o status real do pagamento na API deles — não
//! acredita no corpo da notificação, que qualquer um pode forjar.
//!
//! Sem `MP_ACCESS_TOKEN` a feature fica desligada e as rotas devolvem 503,
//! igual à OpenRouter. O backend tem de subir sem ela.

use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::error::{AppError, AppResult};

pub const BASE_URL_PADRAO: &str = "https://api.mercadopago.com";

#[derive(Clone)]
pub struct MercadoPago {
    http: reqwest::Client,
    token: Option<String>,
    base_url: String,
    /// URL pública que o Mercado Pago chama quando o pagamento muda de status.
    /// `None` = preferência criada sem webhook; serve só para teste manual.
    notification_url: Option<String>,
    /// Chave pública: só o HTML do Payment Brick usa. Não é segredo — ela
    /// identifica a conta para o SDK no navegador; quem cobra é o token.
    public_key: Option<String>,
    /// Modo de teste: o link de pagamento aponta para o sandbox, único lugar
    /// onde cartão de teste é aceito. Detectado no boot por
    /// [MercadoPago::detectar_sandbox] — o prefixo `TEST-` não basta, porque
    /// app Checkout Pro emite credencial de teste também como `APP_USR-`.
    sandbox: bool,
}

/// Comissão do KaveliPay por transação: 1% com piso de R$ 0,49 e teto de
/// R$ 4,90. O piso existe porque o Mercado Pago cobra por transação e um Pix de
/// R$ 3 não paga o custo de processar; o teto, para uma cobrança grande não
/// virar imposto. Cobrança menor que o piso não paga comissão nenhuma.
pub fn taxa_da_transacao(valor: Decimal) -> Decimal {
    let um_por_cento = (valor * Decimal::new(1, 2)).round_dp(2);
    let taxa = um_por_cento.max(Decimal::new(49, 2)).min(Decimal::new(490, 2));
    if taxa >= valor {
        Decimal::ZERO
    } else {
        taxa
    }
}

/// O `/users/me` do MP marca usuário de teste na tag `test_user`.
fn tags_tem_test_user(me: &Value) -> bool {
    me.get("tags")
        .and_then(Value::as_array)
        .is_some_and(|tags| tags.iter().any(|t| t.as_str() == Some("test_user")))
}

/// HMAC-SHA256 em hex, à mão sobre o `sha2` já presente (sem crate `hmac`).
/// Usado só para conferir a assinatura `x-signature` das notificações do MP.
pub fn hmac_sha256_hex(chave: &[u8], mensagem: &[u8]) -> String {
    const BLOCO: usize = 64;
    let mut bloco = [0u8; BLOCO];
    if chave.len() > BLOCO {
        bloco[..32].copy_from_slice(&Sha256::digest(chave));
    } else {
        bloco[..chave.len()].copy_from_slice(chave);
    }
    let ipad: Vec<u8> = bloco.iter().map(|b| b ^ 0x36).collect();
    let opad: Vec<u8> = bloco.iter().map(|b| b ^ 0x5c).collect();
    let mut inner = Sha256::new();
    inner.update(&ipad);
    inner.update(mensagem);
    let mut outer = Sha256::new();
    outer.update(&opad);
    outer.update(inner.finalize());
    outer.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Confere o `x-signature` (`ts=…,v1=…`) do webhook do MP. O manifesto que o
/// MP assina é `id:{data.id};request-id:{x-request-id};ts:{ts};`. Comparação
/// em tempo constante para não vazar o hash esperado por timing.
pub fn validar_assinatura(segredo: &str, data_id: &str, request_id: &str, cabecalho: &str) -> bool {
    let mut ts = None;
    let mut v1 = None;
    for parte in cabecalho.split(',') {
        let Some((k, v)) = parte.split_once('=') else { continue };
        match k.trim() {
            "ts" => ts = Some(v.trim()),
            "v1" => v1 = Some(v.trim()),
            _ => {}
        }
    }
    let (Some(ts), Some(v1)) = (ts, v1) else { return false };
    let manifesto = format!("id:{data_id};request-id:{request_id};ts:{ts};");
    let esperado = hmac_sha256_hex(segredo.as_bytes(), manifesto.as_bytes());
    esperado.len() == v1.len()
        && esperado.bytes().zip(v1.bytes()).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0
}

/// Única conversão para f64 do caminho de dinheiro: a API do Mercado Pago só
/// aceita número em `unit_price`/`marketplace_fee`. O valor cobrado continua
/// sendo o do banco (NUMERIC(19,4)) — isto aqui é a borda com terceiro.
fn decimal_para_f64(valor: Decimal, campo: &str) -> AppResult<f64> {
    valor
        .to_string()
        .parse::<f64>()
        .map_err(|e| AppError::InvalidAmount(format!("{campo} inválido para o pagamento: {e}")))
}

/// Preferência criada: o app abre `init_point` no navegador para pagar.
pub struct Preferencia {
    pub id: String,
    pub init_point: String,
}

/// O que interessa do pagamento consultado. O valor NÃO vem daqui: quem manda
/// é o `amount` da cobrança no nosso banco.
#[derive(Deserialize)]
pub struct Pagamento {
    pub status: String,
    pub external_reference: Option<String>,
    /// Quanto foi efetivamente pago. `None` quando o MP não manda o campo —
    /// nesse caso a checagem de valor é pulada, nunca aprovada por omissão de
    /// dado errado.
    #[serde(default)]
    pub transaction_amount: Option<Decimal>,
}

impl MercadoPago {
    pub fn new(
        token: Option<String>,
        base_url: String,
        notification_url: Option<String>,
        public_key: Option<String>,
        sandbox: bool,
    ) -> AppResult<Self> {
        let http = reqwest::Client::builder()
            // Sem timeout o handler fica pendurado se o Mercado Pago não
            // responder, segurando uma das 10 conexões do pool.
            .timeout(std::time::Duration::from_secs(20))
            .build()
            .map_err(|e| AppError::Internal(anyhow::anyhow!("cliente http: {e}")))?;

        Ok(Self {
            http,
            token: token.filter(|t| !t.trim().is_empty()),
            base_url,
            notification_url: notification_url.filter(|u| !u.trim().is_empty()),
            public_key: public_key.filter(|k| !k.trim().is_empty()),
            sandbox,
        })
    }

    fn token(&self) -> AppResult<&str> {
        self.token.as_deref().ok_or(AppError::Unavailable)
    }

    /// Quem recebe: o token do dono da cobrança quando ele conectou a própria
    /// conta, senão a credencial da aplicação (receita própria, como o
    /// premium). Nunca o contrário — dinheiro de terceiro não passa por aqui.
    fn token_de<'a>(&'a self, dono: Option<&'a str>) -> AppResult<&'a str> {
        match dono {
            Some(t) => Ok(t),
            None => self.token(),
        }
    }

    /// O token é de usuário de teste? `TEST-` resolve na hora; senão pergunta
    /// ao MP (`GET /users/me`): credencial de teste de app Checkout Pro também
    /// começa com `APP_USR-` e só a tag `test_user` distingue. Sem UA o MP
    /// responde 403 (anti-bot) — por isso o header abaixo. Qualquer erro →
    /// produção (`false`): na dúvida, não bloqueia a venda real.
    pub async fn detectar_sandbox(token: Option<&str>, base_url: &str) -> bool {
        let Some(token) = token.filter(|t| !t.trim().is_empty()) else {
            return false;
        };
        if token.starts_with("TEST-") {
            return true;
        }
        let client = match reqwest::Client::builder().timeout(std::time::Duration::from_secs(10)).build() {
            Ok(c) => c,
            Err(_) => return false,
        };
        let resp = client
            .get(format!("{base_url}/users/me"))
            .bearer_auth(token)
            .header("User-Agent", "KaveliPay-Backend/0.1")
            .header("Accept", "application/json")
            .send()
            .await;
        match resp {
            Ok(r) if r.status().is_success() => match r.json::<Value>().await {
                Ok(v) => tags_tem_test_user(&v),
                Err(_) => false,
            },
            _ => false,
        }
    }

    /// O Checkout Pro aponta para o host de sandbox e o premium vai por ele
    /// em vez do Payment Brick quando a credencial é de teste.
    pub fn sandbox(&self) -> bool {
        self.sandbox
    }

    /// Link do Checkout Pro para uma preferência. Produção e sandbox têm hosts
    /// diferentes e o mesmo parâmetro — sandbox só aceita cartão de teste.
    ///
    /// `da_aplicacao` diz com qual token a preferência foi criada: só a
    /// credencial de teste da própria aplicação vive no sandbox. Preferência do
    /// dono (OAuth) é sempre de produção, e mandar para o sandbox daria
    /// "preferência não encontrada".
    pub fn checkout_url(&self, preferencia: &str, da_aplicacao: bool) -> String {
        let host = if self.sandbox && da_aplicacao {
            "https://sandbox.mercadopago.com.br"
        } else {
            "https://www.mercadopago.com.br"
        };
        format!("{host}/checkout/v1/redirect?pref_id={preferencia}")
    }

    /// Base da API — o OAuth monta `{base}/oauth/token` a partir dela.
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// Chave pública do Payment Brick. `None` = sem Mercado Pago configurado.
    pub fn public_key(&self) -> Option<&str> {
        self.public_key.as_deref()
    }

    /// Cria o pagamento direto na API (Payment Brick): o cartão foi
    /// tokenizado no aparelho pelo SDK, então aqui chega só o token.
    /// Devolve o JSON cru porque é ele que o Brick precisa para desenhar a
    /// tela de resultado (Pix inclusive, com o QR).
    pub async fn criar_pagamento(
        &self,
        mut corpo: serde_json::Value,
        dono: Option<&str>,
    ) -> AppResult<serde_json::Value> {
        if let Some(url) = &self.notification_url {
            corpo["notification_url"] = json!(url);
        }

        let token = self.token_de(dono)?;
        for tentativa in 0..2 {
            let resposta = self
                .http
                .post(format!("{}/v1/payments", self.base_url))
                .bearer_auth(token)
                // O Pix exige a chave; sem ela o Mercado Pago recusa o POST.
                .header("X-Idempotency-Key", Uuid::new_v4().to_string())
                .json(&corpo)
                .send()
                .await
                .map_err(|e| AppError::Internal(anyhow::anyhow!("mercadopago: {e}")))?;

            let status = resposta.status();
            let texto = resposta.text().await.unwrap_or_default();
            let json: serde_json::Value = serde_json::from_str(&texto).map_err(|e| {
                AppError::Internal(anyhow::anyhow!("mercadopago: resposta inválida: {e}"))
            })?;

            if status.is_success() {
                return Ok(json);
            }

            let mensagem = json
                .pointer("/message")
                .and_then(|v| v.as_str())
                .unwrap_or("tente outro meio de pagamento");

            // O MP recusa application_fee em Pix e quando o token OAuth é da
            // mesma conta dona da aplicação (erro 2059). Repete sem a comissão
            // para o pagamento não ficar travado.
            if tentativa == 0
                && corpo.get("application_fee").is_some()
                && mensagem.to_lowercase().contains("cannot use application_fee")
            {
                if let Some(obj) = corpo.as_object_mut() {
                    obj.remove("application_fee");
                }
                continue;
            }

            // 4xx é recusa de negócio (cartão recusado, valor inválido): o
            // app precisa mostrar o motivo, então a mensagem deles vai junto.
            return Err(AppError::Validation(format!(
                "o Mercado Pago recusou o pagamento: {mensagem}"
            )));
        }

        Err(AppError::Internal(anyhow::anyhow!(
            "mercadopago: tentativas de pagamento esgotadas"
        )))
    }

    /// Cria a preferência de Checkout Pro. `volta` é para onde o Mercado Pago
    /// manda o pagador depois: o deep link da cobrança no app, ou a página
    /// pública da parte para quem paga no navegador sem ter o app.
    /// `referencia` é o `external_reference` que volta no webhook: o id da
    /// cobrança, ou `parte:<id>` quando o que se cobra é a cota de uma divisão.
    /// `taxa` é a comissão do KaveliPay: o Mercado Pago desconta do vendedor e
    /// deposita na nossa conta (split). Só vale com o token do dono — com a
    /// credencial da aplicação não existe vendedor de quem descontar.
    pub async fn criar_preferencia(
        &self,
        referencia: &str,
        descricao: &str,
        valor: Decimal,
        moeda: &str,
        volta: &str,
        dono: Option<&str>,
        taxa: Option<Decimal>,
    ) -> AppResult<Preferencia> {
        let unit_price = decimal_para_f64(valor, "valor")?;

        let mut corpo = json!({
            "items": [{
                "id": referencia,
                "title": descricao,
                "quantity": 1,
                "currency_id": moeda,
                "unit_price": unit_price,
            }],
            "external_reference": referencia,
            "back_urls": { "success": volta, "pending": volta, "failure": volta },
        });
        if let Some(url) = &self.notification_url {
            corpo["notification_url"] = json!(url);
        }
        if let Some(taxa) = taxa {
            corpo["marketplace_fee"] = json!(decimal_para_f64(taxa, "comissão")?);
        }

        let resposta = self
            .http
            .post(format!("{}/checkout/preferences", self.base_url))
            .bearer_auth(self.token_de(dono)?)
            .json(&corpo)
            .send()
            .await
            .map_err(|e| AppError::Internal(anyhow::anyhow!("mercadopago: {e}")))?;

        let status = resposta.status();
        let texto = resposta.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(AppError::Internal(anyhow::anyhow!(
                "mercadopago recusou a preferência ({status}): {texto}"
            )));
        }

        let json: serde_json::Value = serde_json::from_str(&texto)
            .map_err(|e| AppError::Internal(anyhow::anyhow!("mercadopago: resposta inválida: {e}")))?;

        let id = json
            .get("id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| AppError::Internal(anyhow::anyhow!("mercadopago: preferência sem id")))?;
        // O link é montado aqui em vez de lido da resposta: o `init_point` que
        // o Mercado Pago devolve é sempre o de produção, e em modo de teste
        // (cartão de teste só é aceito no sandbox) o link tem de ser outro.
        Ok(Preferencia {
            id: id.to_string(),
            init_point: self.checkout_url(id, dono.is_none()),
        })
    }

    /// JSON cru do pagamento (Brick): o `pagamento()` tipado não tem o QR do
    /// Pix, e a página precisa dele ao reabrir um Pix pendente já criado.
    pub async fn pagamento_bruto(
        &self,
        id: &str,
        dono: Option<&str>,
    ) -> AppResult<serde_json::Value> {
        let resposta = self
            .http
            .get(format!("{}/v1/payments/{id}", self.base_url))
            .bearer_auth(self.token_de(dono)?)
            .send()
            .await
            .map_err(|e| AppError::Internal(anyhow::anyhow!("mercadopago: {e}")))?;

        let status = resposta.status();
        let texto = resposta.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(AppError::Internal(anyhow::anyhow!(
                "mercadopago: consulta de pagamento falhou ({status}): {texto}"
            )));
        }

        serde_json::from_str(&texto).map_err(|e| {
            AppError::Internal(anyhow::anyhow!("mercadopago: resposta inválida: {e}"))
        })
    }

    /// Consulta o pagamento na fonte. É esta resposta que decide se a cobrança
    /// foi paga — nunca o corpo do webhook.
    pub async fn pagamento(&self, id: &str, dono: Option<&str>) -> AppResult<Pagamento> {
        let resposta = self
            .http
            .get(format!("{}/v1/payments/{id}", self.base_url))
            .bearer_auth(self.token_de(dono)?)
            .send()
            .await
            .map_err(|e| AppError::Internal(anyhow::anyhow!("mercadopago: {e}")))?;

        let status = resposta.status();
        let texto = resposta.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(AppError::Internal(anyhow::anyhow!(
                "mercadopago: consulta de pagamento falhou ({status}): {texto}"
            )));
        }

        serde_json::from_str(&texto)
            .map_err(|e| AppError::Internal(anyhow::anyhow!("mercadopago: resposta inválida: {e}")))
    }

    /// Id do pagamento aprovado desta referência, se já existir. É a segunda
    /// opinião para quando o webhook não chega — sandbox sem URL pública, ou
    /// atraso do Mercado Pago. Quem pagou e voltou vê "confirmado" em vez do
    /// formulário outra vez.
    pub async fn pagamento_aprovado(&self, referencia: &str) -> AppResult<Option<String>> {
        let token = self.token()?;
        let resposta = self
            .http
            .get(format!("{}/v1/payments/search", self.base_url))
            .bearer_auth(token)
            .query(&[
                ("external_reference", referencia),
                ("sort", "date_created"),
                ("criteria", "desc"),
            ])
            .send()
            .await
            .map_err(|e| AppError::Internal(anyhow::anyhow!("mercadopago: {e}")))?;

        let status = resposta.status();
        let texto = resposta.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(AppError::Internal(anyhow::anyhow!(
                "mercadopago: busca de pagamento falhou ({status}): {texto}"
            )));
        }

        let json: serde_json::Value = serde_json::from_str(&texto)
            .map_err(|e| AppError::Internal(anyhow::anyhow!("mercadopago: resposta inválida: {e}")))?;
        Ok(json
            .get("results")
            .and_then(|v| v.as_array())
            .and_then(|lista| {
                lista
                    .iter()
                    .find(|p| p.get("status").and_then(|s| s.as_str()) == Some("approved"))
                    .and_then(|p| p.get("id"))
                    .map(|id| id.to_string().trim_matches('"').to_string())
            }))
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn cliente(sandbox: bool) -> MercadoPago {
        MercadoPago::new(None, BASE_URL_PADRAO.into(), None, None, sandbox).unwrap()
    }

    #[test]
    fn comissao_tem_piso_e_teto() {
        // 1% de 10,00 = 0,10: o piso protege a transação pequena.
        assert_eq!(taxa_da_transacao(Decimal::new(1000, 2)), Decimal::new(49, 2));
        // 1% de 100,00 = 1,00: dentro da faixa, é só a porcentagem.
        assert_eq!(taxa_da_transacao(Decimal::new(10000, 2)), Decimal::new(100, 2));
        // 1% de 1.000,00 = 10,00: o teto impede a comissão de virar imposto.
        assert_eq!(taxa_da_transacao(Decimal::new(100000, 2)), Decimal::new(490, 2));
        // Cobrança menor que o piso não paga comissão: melhor zero que negativo.
        assert_eq!(taxa_da_transacao(Decimal::new(30, 2)), Decimal::ZERO);
    }

    #[test]
    fn sandbox_troca_o_host_do_checkout() {
        // Cartão de teste só é aceito no host de sandbox: trocar o host é o que
        // separa testar de cobrar dinheiro de verdade.
        assert!(cliente(false)
            .checkout_url("p1", true)
            .starts_with("https://www.mercadopago.com.br/checkout"));
        assert!(cliente(true)
            .checkout_url("p1", true)
            .starts_with("https://sandbox.mercadopago.com.br/checkout"));
        assert!(cliente(true).checkout_url("p1", true).ends_with("pref_id=p1"));
        // Preferência criada com o token do dono é de produção mesmo em teste:
        // mandar para o sandbox daria preferência inexistente.
        assert!(cliente(true)
            .checkout_url("p1", false)
            .starts_with("https://www.mercadopago.com.br/checkout"));
    }

    #[test]
    fn hmac_bate_com_rfc4231() {
        // Caso 2 do RFC 4231: chave "Jefe", dados conhecidos.
        assert_eq!(
            hmac_sha256_hex(b"Jefe", b"what do ya want for nothing?"),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn assinatura_do_webhook_confere_e_rejeita() {
        let segredo = "segredo-teste";
        let manifesto = "id:123;request-id:req-9;ts:1700000000;";
        let v1 = hmac_sha256_hex(segredo.as_bytes(), manifesto.as_bytes());
        let cabecalho = format!("ts=1700000000,v1={v1}");
        assert!(validar_assinatura(segredo, "123", "req-9", &cabecalho));
        assert!(!validar_assinatura("outro-segredo", "123", "req-9", &cabecalho));
        assert!(!validar_assinatura(segredo, "124", "req-9", &cabecalho));
        assert!(!validar_assinatura(segredo, "123", "req-9", "v1=abc"));
    }

    #[test]
    fn tag_test_user_decide_o_sandbox() {
        assert!(tags_tem_test_user(&json!({"tags": ["normal", "test_user"]})));
        assert!(!tags_tem_test_user(&json!({"tags": ["normal"]})));
        assert!(!tags_tem_test_user(&json!({})));
    }
}
