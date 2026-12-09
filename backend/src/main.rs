//! Binário do servidor. Falhar no boot é o comportamento correto: melhor
//! nenhum processo do que um processo com segredo padrão ou banco errado.

use kavelipay_backend::config::Config;
use kavelipay_backend::state::AppState;
use kavelipay_backend::{AppError, auth, routes};
use sqlx::postgres::PgPoolOptions;
use std::time::Duration;
use tower_http::trace::TraceLayer;

#[tokio::main]
async fn main() -> Result<(), AppError> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info".into()),
        )
        .init();

    let config = Config::from_env()?;

    // Neon fecha conexões ociosas e suspende o compute no free tier. Um pool
    // que guarda conexão velha por tempo demais falha no primeiro request
    // depois da pausa; timeouts curtos reciclam a conexão e o sqlx reconecta.
    // `sslmode=require` vai na própria DATABASE_URL do Neon.
    //
    // O acquire timeout é de 30s porque o cold start do Neon leva ~5s (medido:
    // conexão de dentro de container até o compute suspenso). Com 5s o boot
    // morria com PoolTimedOut e o Render marcava o deploy como falho — e o
    // primeiro request depois de 5 min de inatividade também estourava. Aqui
    // esperar é o comportamento certo: o banco volta, e quem espera é o
    // cliente do request, não o boot inteiro.
    let db = PgPoolOptions::new()
        .max_connections(config.db_max_connections)
        .acquire_timeout(Duration::from_secs(30))
        .idle_timeout(Duration::from_secs(300))
        .max_lifetime(Duration::from_secs(1800))
        .connect(&config.database_url)
        .await?;

    // Aplica migrations no boot. Sem isto a aplicação sobe contra um schema
    // desatualizado e o primeiro request falha com erro de coluna — mais
    // difícil de diagnosticar do que uma falha de boot explícita.
    sqlx::migrate!("./migrations").run(&db).await?;

    let addr = config.bind_addr.clone();

    if config.admin_token.is_none() {
        tracing::warn!(
            "ADMIN_TOKEN não definida: emissão de código de assinatura \
             desligada (POST /admin/assinaturas/codigos devolve 503)"
        );
    }

    if config.mailer.is_none() {
        tracing::warn!(
            "BREVO_API_KEY e SMTP_HOST não definidas: recuperação de senha desligada \
             (POST /auth/forgot-password devolve 503)"
        );
    }

    let mp_teste = kavelipay_backend::mercadopago::MercadoPago::detectar_sandbox(
        config.mp_access_token.as_deref(),
        &config.mp_base_url,
    )
    .await;
    let mp = kavelipay_backend::mercadopago::MercadoPago::new(
        config.mp_access_token.clone(),
        config.mp_base_url.clone(),
        config.mp_notification_url.clone(),
        config.mp_public_key.clone(),
        mp_teste,
    )?;
    if mp_teste {
        tracing::warn!(
            "Mercado Pago com credencial de TESTE (usuário de teste detectado via /users/me): \
             o checkout aceita cartão de teste e não entra dinheiro. \
             Para vender de verdade use a credencial de produção do painel do MP"
        );
    }
    if config.mp_access_token.is_some() && config.mp_notification_url.is_none() {
        tracing::warn!(
            "MP_NOTIFICATION_URL ausente: o Mercado Pago não avisa o backend do pagamento \
             e a assinatura só ativa se o webhook for chamado por outro caminho"
        );
    }

    let state = AppState {
        db,
        tokens: auth::TokenService::new(
            &config.jwt_secret,
            config.access_token_ttl_minutes,
            config.refresh_token_ttl_days,
        ),
        mp,
        mp_webhook_secret: config.mp_webhook_secret.clone(),
        mp_oauth: match (
            config.mp_client_id.clone(),
            config.mp_client_secret.clone(),
            config.mp_token_key.clone(),
        ) {
            (Some(id), Some(segredo), Some(chave)) => {
                Some(kavelipay_backend::routes::mp_conta::OAuth { id, segredo, chave })
            }
            _ => {
                tracing::warn!(
                    "MP_CLIENT_ID/MP_CLIENT_SECRET/MP_TOKEN_KEY ausentes: conectar conta do \
                     Mercado Pago desligado (GET /mercadopago/conectar devolve 503)"
                );
                None
            }
        },
        public_base_url: config.public_base_url.clone(),
        admin_token: config.admin_token.clone(),
        login_gate: kavelipay_backend::rate_limit::LoginGate::default(),
        convite_gate: kavelipay_backend::rate_limit::LoginGate::default(),
        mailer: config.mailer.clone(),
        reset_gate: Default::default(),
        limite_global: kavelipay_backend::rate_limit::LimiteGlobal::new(
            config.limite_por_minuto,
        ),
        ai: kavelipay_backend::ai::AiClient::new(
            config.openrouter_api_key.clone(),
            config.openrouter_model.clone(),
            config.openrouter_base_url.clone(),
        )?,
        relatorio_gate: Default::default(),
        limites_cobranca: kavelipay_backend::routes::charges::LimitesCobranca {
            teto: config.cobranca_teto,
            teto_dia: config.cobranca_teto_dia,
            teto_novo: config.cobranca_teto_novo,
        },
    };

    if !state.ai.configurado() {
        tracing::warn!(
            "OPENROUTER_API_KEY ausente: análise por IA do relatório desligada \
             (GET /reports/monthly/relatorio devolve 503)"
        );
    }

    let app = routes::router(state.clone())
        // Ordem de fora para dentro: trace, timeout, limite, rotas. O timeout
        // existe para uma consulta travada não segurar uma das 10 conexões do
        // pool até o socket cair; o limite, para um script não virar queda.
        .layer(axum::middleware::from_fn_with_state(
            state,
            routes::limite_global,
        ))
        .layer(tower_http::timeout::TimeoutLayer::with_status_code(
            axum::http::StatusCode::REQUEST_TIMEOUT,
            std::time::Duration::from_secs(30),
        ))
        .layer(TraceLayer::new_for_http());

    let listener = tokio::net::TcpListener::bind(&addr).await?;
    tracing::info!(%addr, "KaveliPay backend no ar");

    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
        .await?;

    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c()
            .await
            .expect("falha ao instalar handler de SIGINT");
    };

    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("falha ao instalar handler de SIGTERM")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {}
        () = terminate => {}
    }

    tracing::info!("encerrando");
}