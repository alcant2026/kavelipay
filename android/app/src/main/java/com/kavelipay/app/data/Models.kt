package com.kavelipay.app.data

import org.json.JSONArray
import org.json.JSONObject

/**
 * Modelos de tela.
 *
 * Dinheiro é `String` aqui, nunca `Double`/`Float`. O backend já serializa
 * `"10.50"` como string e recusa float no request; converter para Double no
 * cliente reintroduziria a perda de precisão em exatamente onde a regra do
 * projeto diz para não ter.
 *
 * TODOS os campos usam `optString`/`optBoolean`, nunca `getString`/`getBoolean`.
 * `getString` lança `JSONException` quando a chave falta, e um parse que estoura
 * dentro de `carregarTudo` derruba a tela inteira sem nenhum erro 4xx — o
 * sintoma não parece com "resposta diferente do esperado", parece bug de app.
 * `optString` devolve "" e `optBoolean` devolve false, e a tela renderiza vazio.
 *
 * Os shapes abaixo foram conferidos contra o backend RODANDO (`GET /auth/me`,
 * `/wallet`, `/bills`, `/splits`, `/charges`, `/history`, `/profile/sessions`,
 * `/categories`, `/reports/monthly`, `/charges/{id}/qr`). Divergir do backend é
 * a forma mais fácil de o app crashar em silêncio.
 */

data class Carteira(
    val id: String,
    val moeda: String,
    val status: String,
    val saldo: String,
    val demonstrativa: Boolean,
)

data class ItemExtrato(
    val id: String,
    val tipo: String,
    val valor: String,
    val descricao: String,
    val isSaida: Boolean,
    val criadoEm: String,
    val categoria: String?,
    val corCategoria: String?,
)

data class Extrato(val itens: List<ItemExtrato>, val saldo: String)

data class ItemDerivacao(
    val transactionId: String,
    val tipo: String,
    val descricao: String?,
    val delta: String,
    val saldoAcumulado: String,
)

data class Derivacao(
    val balance: String,
    val openingBalance: String,
    val demonstrativa: Boolean,
    val formula: String,
    val itens: List<ItemDerivacao>,
)

data class ItemConta(
    val id: String,
    val descricao: String,
    val beneficiario: String?,
    val amount: String,
    val dueDate: String,
    val status: String,
    val isOverdue: Boolean,
)

data class ListaContas(val itens: List<ItemConta>, val balance: String)

data class Categoria(
    val id: String,
    val nome: String,
    val kind: String,
    val cor: String?,
    /** `true` para as 14 semeadas no cadastro. O backend sempre manda cor,
     *  então sem este campo a UI não distingue padrão de criada pelo usuário. */
    val padrao: Boolean = false,
)

data class Relatorio(
    val month: String?,
    val demonstrativa: Boolean,
    val income: String,
    val expense: String,
    val net: String,
    val balance: String,
    val fatiasDespesa: List<Fatia>,
)

data class Fatia(
    val nome: String,
    val total: String,
    val share: Double,
    val count: Long,
)

data class Notificacao(
    val id: String,
    val type: String,
    val title: String,
    val body: String?,
    val readAt: String?,
)

// ── Splits ────────────────────────────────────────────────────────────────────
data class ItemSplitParte(
    val id: String,
    val name: String,
    /**
     * O backend chama de `owed_amount`, não `amount`. Ler `amount` dava "" e a
     * tela mostrava "R$ 0,00" ao lado de uma parte que devia ter 50,00.
     */
    val amount: String,
    val settledAt: String?,
    /** Link público para o participante pagar no Mercado Pago. `null` quando quitada. */
    val link: String?,
    /** Conta KaveliPay ligada pelo e-mail. `null` = nome livre, sem score. */
    val participantUserId: String? = null,
    /** Score atual do participante ligado (o mesmo que ele vê na home). */
    val participantScore: Int? = null,
)

data class ItemSplit(
    val id: String,
    val description: String,
    val totalAmount: String,
    val pendingAmount: String,
    val partes: List<ItemSplitParte>,
    /** Vencimento das partes (ISO). Aberta vencida derruba o score do ligado. */
    val venceEm: String? = null,
)

data class ListaSplits(val itens: List<ItemSplit>)

// ── Charges (Cobranças) ───────────────────────────────────────────────────────
data class ChargeQr(
    val payload: String,
    val format: String,
    val provider: String,
    // Link https para quem NÃO tem o app: abre a página de pagamento no navegador.
    // Vazio quando o backend ainda não devolve (cobrança criada, não o /qr).
    val link: String = "",
)

data class ItemCharge(
    val id: String,
    val description: String,
    val amount: String,
    val debtorName: String,
    val status: String,
    val qr: ChargeQr?,
)

data class ListaCharges(val itens: List<ItemCharge>)

/**
 * Cobrança como quem RECEBEU o link a vê (`GET /cobranca/{token}`).
 *
 * Não é `ItemCharge`: essa é a visão do dono (tem id, devedor, QR). Aqui só
 * existe o que a rota pública devolve — e o valor vem do servidor, nunca do
 * link. `cobrador`/`vencimento` são opcionais no backend.
 */
data class CobrancaPublica(
    val descricao: String,
    val valor: String,
    val moeda: String,
    val status: String,
    val vencimento: String?,
    val cobrador: String?,
)

// ── Histórico ─────────────────────────────────────────────────────────────────
data class ItemHistorico(
    val kind: String,
    val title: String,
    val amount: String,
    val isSaida: Boolean,
    /** `occurred_at` da API — a data do evento, não a de criação da linha. */
    val criadoEm: String,
)

data class Historico(val itens: List<ItemHistorico>, val balance: String)

// ── Perfil / Sessões ──────────────────────────────────────────────────────────
/**
 * O backend devolve `user_id`, não `id` (ver `ProfileResponse` em
 * `routes/profile.rs`). Ler `id` era `getString` numa chave inexistente — ou
 * seja, `JSONException`, ou seja crash.
 */
data class Perfil(
    val id: String,
    val email: String,
    val displayName: String?,
    /** Chave Pix que quem cobra mostra no link público. `null` = sem chave. */
    val pixChave: String?,
)

/**
 * O backend devolve `expires_at`, e **não** tem `last_used_at` nem `current`.
 * Não inventar `current`: o backend não sabe qual das sessões é a atual, e
 * marcar a errada faria o botão de revogar sumir na sessão errada.
 */
data class Sessao(
    val id: String,
    val createdAt: String,
    val expiresAt: String,
)

data class ListaSessoes(val itens: List<Sessao>)

// ── Plano / Assinatura ────────────────────────────────────────────────────────
/**
 * Espelha o `PlanoResponse` de `routes/billing.rs`.
 *
 * `premium` é derivado no backend (`plano.is_some()`); [plano] é o nome do
 * plano vigente ("mensal"/"anual") e [periodoFim] é a data de término em ISO
 * 8601. Os preços chegam como **string** porque são `Money` no Rust — nunca
 * converter para `Double`.
 *
 * [accessToken] só vem no `POST /billing/ativar`: é o token novo com o claim
 * `premium`. O `GET /billing/plano` devolve o campo ausente.
 */
data class Plano(
    val premium: Boolean,
    val plano: String?,
    val periodoFim: String?,
    val recursosPremium: List<String>,
    val precoMensal: String,
    val precoAnual: String,
    val accessToken: String?,
)

/**
 * Conta do Mercado Pago que recebe as cobranças desta pessoa.
 *
 * `null` em [ContaMp] (estado da tela) = ainda não perguntamos; desconectado
 * de verdade é `conectado = false`.
 */
data class ContaMp(
    val conectado: Boolean,
    val mpUserId: Long?,
)

// ── Conversão ───────────────────────────────────────────────────────────────

fun JSONObject.paraCarteira() = Carteira(
    id = optString("wallet_id"),
    moeda = optString("currency", "BRL"),
    status = optString("status"),
    saldo = optString("balance", "0.00"),
    demonstrativa = optBoolean("is_demonstrative", true),
)

fun JSONObject.paraExtrato() = Extrato(
    itens = optJSONArray("items").paraObjetos { it.paraItemExtrato() },
    saldo = optString("balance", "0.00"),
)

fun JSONObject.paraItemExtrato() = ItemExtrato(
    id = optString("transaction_id"),
    tipo = optString("type"),
    valor = optString("amount", "0.00"),
    descricao = optString("description"),
    isSaida = optBoolean("is_saida"),
    criadoEm = optString("created_at"),
    categoria = anulavel("category"),
    corCategoria = anulavel("category_color"),
)

fun JSONObject.paraDerivacao() = Derivacao(
    balance = optString("balance", "0.00"),
    openingBalance = optString("opening_balance", "0.00"),
    demonstrativa = optBoolean("is_demonstrative", true),
    formula = optString("derivation"),
    itens = optJSONArray("items").paraObjetos { it.paraItemDerivacao() },
)

fun JSONObject.paraItemDerivacao() = ItemDerivacao(
    transactionId = optString("transaction_id"),
    tipo = optString("type"),
    descricao = anulavel("description"),
    delta = optString("delta", "0.00"),
    saldoAcumulado = optString("running_balance", "0.00"),
)

fun JSONObject.paraListaContas() = ListaContas(
    itens = optJSONArray("items").paraObjetos { it.paraItemConta() },
    balance = optString("balance", "0.00"),
)

fun JSONObject.paraItemConta() = ItemConta(
    id = optString("id"),
    descricao = optString("description"),
    beneficiario = anulavel("beneficiario"),
    amount = optString("amount", "0.00"),
    dueDate = optString("due_date"),
    status = optString("status"),
    isOverdue = optBoolean("is_overdue"),
)

fun JSONObject.paraRelatorio() = Relatorio(
    month = anulavel("month"),
    demonstrativa = optBoolean("is_demonstrative", true),
    income = optString("income", "0.00"),
    expense = optString("expense", "0.00"),
    net = optString("net", "0.00"),
    balance = optString("balance", "0.00"),
    fatiasDespesa = optJSONArray("by_expense_category").paraObjetos { it.paraFatia() },
)

fun JSONObject.paraFatia() = Fatia(
    nome = optString("name"),
    total = optString("total", "0.00"),
    share = optDouble("share", 0.0),
    count = optLong("count", 0),
)

fun JSONObject.paraNotificacao() = Notificacao(
    id = optString("id"),
    type = optString("type"),
    title = optString("title"),
    body = anulavel("body"),
    readAt = anulavel("read_at"),
)

// ── Splits ────────────────────────────────────────────────────────────────────
fun JSONObject.paraListaSplits() = ListaSplits(
    itens = optJSONArray("items").paraObjetos { it.paraItemSplit() }
)

fun JSONObject.paraItemSplit() = ItemSplit(
    id = optString("id"),
    description = optString("description"),
    totalAmount = optString("total_amount", "0.00"),
    pendingAmount = optString("pending_amount", "0.00"),
    partes = optJSONArray("parts").paraObjetos { it.paraItemSplitParte() },
    venceEm = anulavel("vence_em"),
)

fun JSONObject.paraItemSplitParte() = ItemSplitParte(
    id = optString("id"),
    name = optString("name"),
    amount = optString("owed_amount", "0.00"),
    settledAt = anulavel("settled_at"),
    link = anulavel("link"),
    participantUserId = anulavel("participant_user_id"),
    participantScore = if (isNull("participant_score")) null else optInt("participant_score"),
)

// ── Charges ────────────────────────────────────────────────────────────────────
fun JSONObject.paraListaCharges() = ListaCharges(
    itens = optJSONArray("items").paraObjetos { it.paraItemCharge() }
)

fun JSONObject.paraItemCharge() = ItemCharge(
    id = optString("id"),
    description = optString("description"),
    amount = optString("amount", "0.00"),
    debtorName = optString("debtor_name"),
    status = optString("status"),
    qr = if (isNull("qr")) null else optJSONObject("qr")?.paraChargeQr()
)

fun JSONObject.paraChargeQr() = ChargeQr(
    payload = optString("payload"),
    format = optString("format"),
    provider = optString("provider"),
    link = optString("link"),
)

fun JSONObject.paraCobrancaPublica() = CobrancaPublica(
    descricao = optString("description"),
    valor = optString("amount", "0.00"),
    moeda = optString("currency", "BRL"),
    status = optString("status"),
    // `null` explícito vira `optString` = "null" no org.json — testar `isNull`
    // antes é o que evita "De: null" na tela.
    vencimento = if (isNull("due_date")) null else optString("due_date").takeIf { it.isNotBlank() },
    cobrador = if (isNull("cobrador")) null else optString("cobrador").takeIf { it.isNotBlank() },
)

// ── Histórico ──────────────────────────────────────────────────────────────────
fun JSONObject.paraHistorico() = Historico(
    itens = optJSONArray("items").paraObjetos { it.paraItemHistorico() },
    balance = optString("balance", "0.00"),
)

/**
 * `occurred_at`, não `created_at` — o histórico unifica transação, boleto,
 * cobrança e divisão, e o campo é a data do evento de cada um.
 */
fun JSONObject.paraItemHistorico() = ItemHistorico(
    kind = optString("kind"),
    title = optString("title"),
    amount = optString("amount", "0.00"),
    isSaida = optBoolean("is_saida"),
    // `occurred_at`, não `created_at`: o feed unificado serve eventos que não
    // são linhas do ledger (uma cobrança recebida, um boleto cancelado), e o
    // campo se chama `occurred_at`.
    criadoEm = optString("occurred_at").ifBlank { optString("created_at") },
)

// ── Perfil / Sessões ──────────────────────────────────────────────────────────
fun JSONObject.paraPerfil() = Perfil(
    id = optString("user_id"),
    email = optString("email"),
    displayName = anulavel("display_name"),
    pixChave = anulavel("pix_chave"),
)

fun JSONObject.paraListaSessoes() = ListaSessoes(
    itens = optJSONArray("items").paraObjetos { it.paraSessao() }
)

fun JSONObject.paraSessao() = Sessao(
    id = optString("id"),
    createdAt = optString("created_at"),
    expiresAt = optString("expires_at"),
)

/**
 * Parser do `PlanoResponse`. Usa `opt*` em tudo para uma resposta parcial não
 * derrubar a tela: sem plano vira grátis, sem preço vira "0.00" (string, nunca
 * float). `recursos_premium` é um array de strings, não de objetos — por isso
 * não usa `paraObjetos`.
 */
fun JSONObject.paraPlano(): Plano {
    val recursos = optJSONArray("recursos_premium")
    val recursosPremium = if (recursos == null) emptyList() else
        (0 until recursos.length()).mapNotNull {
            recursos.optString(it).takeIf { texto -> texto.isNotBlank() }
        }
    return Plano(
        premium = optBoolean("premium", false),
        plano = anulavel("plano"),
        periodoFim = anulavel("periodo_fim"),
        recursosPremium = recursosPremium,
        precoMensal = optString("preco_mensal", "0.00"),
        precoAnual = optString("preco_anual", "0.00"),
        accessToken = anulavel("access_token"),
    )
}

/**
 * `optString` numa chave ausente devolve **""**, não null — `isNull` só é true
 * para JSON null explícito. Sem esta distinção, `display_name: null` viraria
 * "" e a tela mostraria "(não definido)" para um nome que existe.
 */
private fun JSONObject.anulavel(chave: String): String? =
    if (isNull(chave)) null else optString(chave).takeIf { it.isNotBlank() }

/**
 * `JSONArray` nulo vira lista vazia, nunca crash: `optJSONArray` devolve null
 * quando a chave não existe, e um NPE em um campo opcional derrubaria a tela
 * inteira em vez de renderizar vazio.
 */
internal fun <T> JSONArray?.paraObjetos(transform: (JSONObject) -> T): List<T> {
    if (this == null) return emptyList()
    return (0 until length()).mapNotNull { i ->
        optJSONObject(i)?.let(transform)
    }
}

fun JSONObject.paraContaMp(): ContaMp = ContaMp(
    conectado = optBoolean("conectado", false),
    mpUserId = if (isNull("mp_user_id")) null else optLong("mp_user_id"),
)

// ── Caixinhas (empréstimo registrado entre conhecidos) ────────────────────────
/**
 * Espelha `routes/caixinhas.rs`. Fora do ledger: nada aqui move saldo, e TODOS
 * os valores derivados (`arrecadado`, `falta_mes`, `rendimento_disponivel`…)
 * vêm prontos do servidor — a tela nunca recalcula dinheiro.
 *
 * A caixinha é privada: só entra quem recebe o código do dono. Os modelos
 * carregam `papel` ("dono"/"membro") porque a mesma tela muda de ação conforme
 * quem está olhando.
 */
data class ItemCaixinha(
    val id: String,
    val nome: String,
    val papel: String,
    val valorPedido: String,
    val taxaMensal: String,
    val arrecadado: String,
    val progresso: Float,
    /** Reputação do responsável (0..1000), derivada dos movimentos no servidor. */
    val responsavelScore: Int,
    /** Membros distintos com aporte confirmado — lastro do score. */
    val responsavelEvidencias: Int,
    val criadoEm: String,
)

data class ListaCaixinhas(val itens: List<ItemCaixinha>)

data class DonoCaixinha(
    val userId: String,
    val nome: String,
    val telefone: String?,
)

data class MembroCaixinha(
    val userId: String,
    val nome: String,
    val telefone: String?,
    val aportado: String,
    val saldoEmAberto: String,
    val devidoMes: String,
    val pagoMes: String,
    val faltaMes: String,
    val rendimentoDisponivel: String,
    val rendimentoPendente: Boolean,
)

data class MovimentoCaixinha(
    val id: String,
    /** APORTE | RENDIMENTO | DEVOLUCAO (maiúsculo, como o servidor manda). */
    val tipo: String,
    val membroId: String,
    val membroNome: String,
    val valor: String,
    /** "YYYY-MM" ou null (só rendimento tem competência). */
    val competencia: String?,
    /** PROPOSTO | CONFIRMADO | RECUSADO | CANCELADO. */
    val status: String,
    val propostoPor: String,
    val criadoEm: String,
    val confirmadoEm: String?,
)

data class DetalheCaixinha(
    val id: String,
    val nome: String,
    val papel: String,
    val dono: DonoCaixinha,
    val valorPedido: String,
    val taxaMensal: String,
    val previsaoQuitacao: String?,
    val arrecadado: String,
    /** Só o dono recebe; soma de propostas de terceiros vem null pro membro. */
    val arrecadadoPendente: String?,
    val disponivelAporte: String,
    val progresso: Float,
    /** Reputação do responsável (0..1000), igual para dono e membros. */
    val responsavelScore: Int,
    /** Membros distintos com aporte confirmado — lastro do score. */
    val responsavelEvidencias: Int,
    /** Só o dono vê; código de convite ativo. */
    val convite: String?,
    val membros: List<MembroCaixinha>,
    /** Só o dono recebe; membro vem null. */
    val totalDevidoMes: String?,
    val totalPagoMes: String?,
    val totalFaltaMes: String?,
    val movimentos: List<MovimentoCaixinha>,
)

fun JSONObject.paraItemCaixinha() = ItemCaixinha(
    id = optString("id"),
    nome = optString("nome"),
    papel = optString("papel"),
    valorPedido = optString("valor_pedido", "0.00"),
    taxaMensal = optString("taxa_mensal", "0"),
    arrecadado = optString("arrecadado", "0.00"),
    progresso = optDouble("progresso", 0.0).toFloat(),
    responsavelScore = optInt("responsavel_score", 500),
    responsavelEvidencias = optInt("responsavel_evidencias"),
    criadoEm = optString("criado_em"),
)

fun JSONObject.paraListaCaixinhas() = ListaCaixinhas(
    itens = optJSONArray("items").paraObjetos { it.paraItemCaixinha() },
)

fun JSONObject.paraDonoCaixinha() = DonoCaixinha(
    userId = optString("user_id"),
    nome = optString("nome"),
    telefone = anulavel("telefone"),
)

fun JSONObject.paraMembroCaixinha() = MembroCaixinha(
    userId = optString("user_id"),
    nome = optString("nome"),
    telefone = anulavel("telefone"),
    aportado = optString("aportado", "0.00"),
    saldoEmAberto = optString("saldo_em_aberto", "0.00"),
    devidoMes = optString("devido_mes", "0.00"),
    pagoMes = optString("pago_mes", "0.00"),
    faltaMes = optString("falta_mes", "0.00"),
    rendimentoDisponivel = optString("rendimento_disponivel", "0.00"),
    rendimentoPendente = optBoolean("rendimento_pendente"),
)

fun JSONObject.paraMovimentoCaixinha() = MovimentoCaixinha(
    id = optString("id"),
    tipo = optString("tipo"),
    membroId = optString("membro_id"),
    membroNome = optString("membro_nome"),
    valor = optString("valor", "0.00"),
    competencia = anulavel("competencia"),
    status = optString("status"),
    propostoPor = optString("proposto_por"),
    criadoEm = optString("criado_em"),
    confirmadoEm = anulavel("confirmado_em"),
)

fun JSONObject.paraDetalheCaixinha() = DetalheCaixinha(
    id = optString("id"),
    nome = optString("nome"),
    papel = optString("papel"),
    dono = optJSONObject("dono")?.paraDonoCaixinha() ?: DonoCaixinha("", "", null),
    valorPedido = optString("valor_pedido", "0.00"),
    taxaMensal = optString("taxa_mensal", "0"),
    previsaoQuitacao = anulavel("previsao_quitacao"),
    arrecadado = optString("arrecadado", "0.00"),
    arrecadadoPendente = anulavel("arrecadado_pendente"),
    disponivelAporte = optString("disponivel_aporte", "0.00"),
    progresso = optDouble("progresso", 0.0).toFloat(),
    responsavelScore = optInt("responsavel_score", 500),
    responsavelEvidencias = optInt("responsavel_evidencias"),
    convite = anulavel("convite"),
    membros = optJSONArray("membros").paraObjetos { it.paraMembroCaixinha() },
    totalDevidoMes = anulavel("total_devido_mes"),
    totalPagoMes = anulavel("total_pago_mes"),
    totalFaltaMes = anulavel("total_falta_mes"),
    movimentos = optJSONArray("movimentos").paraObjetos { it.paraMovimentoCaixinha() },
)

// ── Planejamento (orçamento, metas, resumo) ──────────────────────────────────

/** Parte de divisão do usuário vencendo em até 3 dias (aviso prévio). */
data class DividaVencendo(
    val description: String,
    val valor: String,
    val venceEm: String,
    val dono: String,
)

fun JSONObject.paraDividaVencendo() = DividaVencendo(
    description = optString("description"),
    valor = optString("valor", "0.00"),
    venceEm = optString("vence_em"),
    dono = optString("dono"),
)

/** Parte em aberto do usuário: `GET /splits/minhas-partes` ("você deve"). */
data class MinhaParte(
    val splitId: String,
    val description: String,
    val valor: String,
    val venceEm: String,
    val dono: String,
)

fun JSONObject.paraMinhaParte() = MinhaParte(
    splitId = optString("split_id"),
    description = optString("description"),
    valor = optString("valor", "0.00"),
    venceEm = optString("vence_em"),
    dono = optString("dono"),
)

/** `GET /wallet/resumo`. */
data class ResumoCarteira(
    val saldo: String,
    val comprometido: String,
    val disponivel: String,
    val previsaoFimMes: String,
    val contasPendentes: Int,
    val responsavelScore: Int,
    val responsavelEvidencias: Int,
    val dividaVencendo: List<DividaVencendo> = emptyList(),
)

fun JSONObject.paraResumo() = ResumoCarteira(
    saldo = optString("saldo", "0.00"),
    comprometido = optString("comprometido", "0.00"),
    disponivel = optString("disponivel", "0.00"),
    previsaoFimMes = optString("previsao_fim_mes", "0.00"),
    contasPendentes = optInt("contas_pendentes"),
    responsavelScore = optInt("responsavel_score", 500),
    responsavelEvidencias = optInt("responsavel_evidencias", 0),
    dividaVencendo = optJSONArray("divida_vencendo").paraObjetos { it.paraDividaVencendo() },
)

/** `GET /orcamentos`. `mes == null` = teto permanente. */
data class Orcamento(
    val id: String,
    val categoryId: String?,
    val categoryName: String,
    val categoryColor: String?,
    val valor: String,
    val mes: String?,
    val gasto: String,
    val progresso: Float,
)

fun JSONObject.paraOrcamento() = Orcamento(
    id = optString("id"),
    categoryId = if (isNull("category_id")) null else optString("category_id"),
    categoryName = optString("category_name"),
    categoryColor = if (isNull("category_color")) null else optString("category_color"),
    valor = optString("valor", "0.00"),
    mes = if (isNull("mes")) null else optString("mes"),
    gasto = optString("gasto", "0.00"),
    progresso = optDouble("progresso", 0.0).toFloat(),
)

/** `GET /metas`. */
data class Meta(
    val id: String,
    val nome: String,
    val valorAlvo: String,
    val guardado: String,
    val progresso: Float,
    val prazo: String?,
    val falta: String,
    val criadoEm: String,
)

fun JSONObject.paraMeta() = Meta(
    id = optString("id"),
    nome = optString("nome"),
    valorAlvo = optString("valor_alvo", "0.00"),
    guardado = optString("guardado", "0.00"),
    progresso = optDouble("progresso", 0.0).toFloat(),
    prazo = anulavel("prazo"),
    falta = optString("falta", "0.00"),
    criadoEm = optString("criado_em"),
)

/** `GET /splits/pendentes` — agregado por nome. */
data class Devedor(
    val nome: String,
    val total: String,
    val partes: Int,
)

fun JSONObject.paraDevedor() = Devedor(
    nome = optString("name"),
    total = optString("total", "0.00"),
    partes = optInt("partes"),
)

/** `POST /bills/parcelar`. */
data class Parcela(
    val numero: Int,
    val amount: String,
    val dueDate: String,
    val billId: String,
)

data class Parcelamento(
    val parcelas: List<Parcela>,
    val total: String,
)

fun JSONObject.paraParcelamento() = Parcelamento(
    parcelas = optJSONArray("parcelas").paraObjetos { it.paraParcela() },
    total = optString("total", "0.00"),
)

fun JSONObject.paraParcela() = Parcela(
    numero = optInt("numero"),
    amount = optString("amount", "0.00"),
    dueDate = optString("due_date"),
    billId = optString("bill_id"),
)

/**
 * Oferta da vitrine de parceiros (`GET /parceiros`).
 *
 * SEM PREÇO de propósito (ver `migrations/0011_parceiros.sql`): o preço
 * verdadeiro é sempre o da loja, no destino. `destinoUrl` já traz os
 * parâmetros de rastreio — não reescrever (adulteraria a comissão).
 */
data class OfertaParceiro(
    val id: String,
    val loja: String,
    val titulo: String,
    val imagemUrl: String,
    val destinoUrl: String,
)

internal fun JSONObject.paraOfertaParceiro() = OfertaParceiro(
    id = optString("id"),
    loja = optString("loja"),
    titulo = optString("titulo"),
    imagemUrl = if (isNull("imagem_url")) "" else optString("imagem_url"),
    destinoUrl = optString("destino_url"),
)

data class PaginaParceiros(
    val itens: List<OfertaParceiro>,
    val total: Int,
    val limit: Int,
    val offset: Int,
)

internal fun JSONObject.paraPaginaParceiros() = PaginaParceiros(
    itens = optJSONArray("itens").paraObjetos { it.paraOfertaParceiro() },
    total = optInt("total"),
    limit = optInt("limit", 10),
    offset = optInt("offset"),
)
