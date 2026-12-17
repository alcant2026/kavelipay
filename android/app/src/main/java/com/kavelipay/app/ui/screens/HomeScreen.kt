package com.kavelipay.app.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.DonutSmall
import androidx.compose.material.icons.filled.Flag
import androidx.compose.material.icons.filled.Inventory2
import androidx.compose.material.icons.filled.Label
import androidx.compose.material.icons.filled.Notifications
import androidx.compose.material.icons.filled.Payments
import androidx.compose.material.icons.filled.Person
import androidx.compose.material.icons.filled.PieChart
import androidx.compose.material.icons.filled.QrCode
import androidx.compose.material.icons.filled.ReceiptLong
import androidx.compose.material.icons.filled.Remove
import androidx.compose.material.icons.filled.Savings
import androidx.compose.material.icons.filled.Storefront
import androidx.compose.material.icons.filled.SwapHoriz
import androidx.compose.material.icons.filled.TrendingUp
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.kavelipay.app.data.ItemConta
import com.kavelipay.app.ui.AppViewModel
import com.kavelipay.app.ui.components.KpAcaoItem
import com.kavelipay.app.ui.components.KpBadgeCritico
import com.kavelipay.app.ui.components.KpBadgeNeutra
import com.kavelipay.app.ui.components.KpBotaoPrimario
import com.kavelipay.app.ui.components.KpBotaoSecundario
import com.kavelipay.app.ui.components.KpCard
import com.kavelipay.app.ui.components.KpMenuRow
import com.kavelipay.app.ui.components.KpEtiqueta
import com.kavelipay.app.ui.components.KpEstruturaAba
import com.kavelipay.app.ui.components.KpFilaAcoes
import com.kavelipay.app.ui.components.KpHeroCardSaldo
import com.kavelipay.app.ui.components.KpLinhaResumo
import com.kavelipay.app.ui.components.KpTopBar
import com.kavelipay.app.ui.components.KpVazio
import com.kavelipay.app.ui.components.Money
import com.kavelipay.app.ui.components.Money.LinhaLancamento
import com.kavelipay.app.ui.components.Money.brl
import com.kavelipay.app.ui.theme.KpTheme
import com.kavelipay.app.ui.theme.LimeMarca
import com.kavelipay.app.ui.theme.RaioCard
import com.kavelipay.app.ui.theme.Spacing
import com.kavelipay.app.ui.theme.TituloCard
import com.kavelipay.app.ui.theme.TituloTela
import com.kavelipay.app.ui.theme.VerdeEscuro
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

/**
 * Home — padrão Nubank:
 * 1. TopBar (saudação + tema + notificações + ocultar saldo)
 * 2. Saldo herói (GET /wallet) com selo Demonstrativo + toggle ocultar
 * 3. Fila de ações (LazyRow horizontal): Entrada, Despesa, Cobrar, Dividir —
 *    as quatro coisas que a pessoa faz toda semana. Oito atalhos numa tela só
 *    era um painel de avião para quem só quer anotar "paguei 50 no mercado".
 * 4. Bloco "Contas a pagar" com badges de vencido
 * 5. Cartão "Mais" (o que não cabe em atalho nem em aba)
 * 6. Últimos lançamentos (extrato resumido)
 * 7. TabBar inferior 5 abas
 *
 * REGRA DE OURO desta tela: cada destino aparece UMA vez.
 * Aba = lista (Contas, Histórico, Cobranças). Atalho = criar (Entrada,
 * Despesa, Boleto, Cobrar). Cartão "Mais" = só o que não cabe em nenhum dos
 * dois (Relatório, Categorias). "Ver todas" é overflow do bloco que ele resume,
 * não atalho — por isso pode repetir a aba: ali ele significa "o resto desta
 * lista", sem sair do contexto do cartão.
 * Quando um atalho apontava para a mesma lista da aba, a Home tinha dois
 * caminhos para o mesmo lugar, com rótulos diferentes, e nenhum deles criava
 * nada — o verbo "Boleto" abria a lista em vez de cadastrar o boleto.
 */
@Composable
fun KpHomeScreen(
    vm: AppViewModel,
    aoVerDerivacao: () -> Unit,
    aoNovaTransacao: () -> Unit,
    aoVerContas: () -> Unit,
    aoVerRelatorio: () -> Unit,
    aoVerCobrancas: () -> Unit,
    aoVerDivisoes: () -> Unit,
    aoVerHistorico: () -> Unit,
    aoVerCategorias: () -> Unit,
    aoVerPerfil: () -> Unit,
    aoVerCaixinhas: () -> Unit = {},
    aoVerOrcamentos: () -> Unit = {},
    aoVerMetas: () -> Unit = {},
    aoVerDevedores: () -> Unit = {},
    aoVerParceiros: () -> Unit = {},
    // Defaults para a Home continuar compilável sem quem os injeta (o Nav
    // antigo não passa esses quatro); quem alimenta é a raiz, no commit que
    // traz as rotas novas.
    aoVerNotificacoes: () -> Unit = {},
    aoNovaDespesa: () -> Unit = {},
    // Atalho = criar. "Boleto" e "Cobrar" abriam as LISTAS — que já são a aba
    // "Contas" e a aba "Cobranças" — então dois caminhos davam no mesmo lugar
    // e nenhum cadastrava nada. Agora eles abrem o formulário.
    aoNovaConta: () -> Unit = {},
    aoNovaCharge: () -> Unit = {},
    temaEscuro: Boolean = false,
    aoAlternarTema: () -> Unit = {},
    // Quem manda na aba é a raiz: a TabBar aparece nas CINCO abas, então o
    // índice não pode morrer com a Home na pilha.
    abaAtual: Int = 0,
    aoMudarAba: (Int) -> Unit = {},
) {
    val estado by vm.estado.collectAsState()

    // Estado local da UI
    var ocultarSaldo by remember { mutableStateOf(false) }

    // TopBar callbacks. O tema NÃO mora aqui: quem persiste e reaplica a
    // escolha é a raiz (MainActivity) — um `dark` local só trocava o ícone e
    // sumia ao fechar o app.
    val aoToggleTema = { aoAlternarTema() }

    KpEstruturaAba(
        abaAtual = abaAtual,
        aoMudarAba = aoMudarAba,
        topBar = {
            KpTopBar(
                saudacao = "Olá",
                // O topo cumprimenta quem está logado, não a marca.
                nomeUsuario = estado.perfil?.displayName,
                aoToggleTema = aoToggleTema,
                aoVerNotificacoes = aoVerNotificacoes,
                dark = temaEscuro,
                naoLidas = estado.naoLidas,
            )
        },
    ) { padding ->
        LazyColumn(
            modifier = Modifier
                .fillMaxSize()
                .padding(padding),
            contentPadding = PaddingValues(
                start = Spacing.md,
                end = Spacing.md,
                top = Spacing.sm,
                // Sem "+ altura da TabBar": a TabBar vive no `bottomBar` do
                // Scaffold e o `padding` acima já reserva o espaço dela.
                // Somar 64dp de novo deixava um vão morto no fim da rolagem.
                bottom = Spacing.xl,
            ),
            verticalArrangement = Arrangement.spacedBy(Spacing.md),
        ) {
            // 1. Saldo herói
            item {
                // Locais: `estado` vem de `by`, e o compilador não permite
                // smart cast direto nas propriedades dele.
                val erro = estado.erro
                val carteira = estado.carteira
                when {
                    // Falha: mensagem reutilizável, NUNCA "R$ 0,00" — zero
                    // parece "você não tem saldo" e é mentira.
                    erro != null -> KpMensagemErro(erro)
                    // Ainda_carregando: spinner no lugar do valor, nunca
                    // "R$ 0,00" provisório.
                    carteira == null -> Box(
                        modifier = Modifier.fillMaxWidth(),
                        contentAlignment = Alignment.Center,
                    ) {
                        CircularProgressIndicator()
                    }
                    else -> KpHeroCardSaldo(
                        saldo = carteira.saldo,
                        moeda = carteira.moeda,
                        demonstrativa = carteira.demonstrativa,
                        aoVerDerivacao = aoVerDerivacao,
                        aoToggleOcultar = { ocultarSaldo = !ocultarSaldo },
                        oculto = ocultarSaldo,
                    )
                }
            }

            // 1b. Resumo da carteira: disponível × comprometido + score. Derivado do
            // ledger + boletos PENDING. Só aparece quando o resumo carregou —
            // a Home nunca mostra "R$ 0,00" provisório.
            estado.resumo?.let { resumo ->
                item {
                    KpCard(Modifier.fillMaxWidth()) {
                        Column(Modifier.padding(Spacing.md)) {
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.SpaceBetween,
                            ) {
                                Text("Disponível", style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                                Text("R$ ${brl(resumo.disponivel)}", style = MaterialTheme.typography.bodyLarge, fontWeight = FontWeight.Bold)
                            }
                            Spacer(Modifier.height(Spacing.xs))
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.SpaceBetween,
                            ) {
                                Text("Comprometido", style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                                Text("R$ ${brl(resumo.comprometido)}", style = MaterialTheme.typography.bodyMedium)
                            }
                            if (resumo.contasPendentes > 0) {
                                Spacer(Modifier.height(Spacing.xs))
                                Text(
                                    "${resumo.contasPendentes} ${if (resumo.contasPendentes == 1) "conta em aberto" else "contas em aberto"}",
                                    style = MaterialTheme.typography.labelSmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                            // Score do responsável (se tiver caixinhas como dono
                            // ou dívidas quitadas/atrasadas como participante).
                            // Abaixo de 500 também mostra: é penalidade, não ausência.
                            if (resumo.responsavelScore != 500 || resumo.responsavelEvidencias > 0) {
                                Spacer(Modifier.height(Spacing.xs))
                                Row(
                                    modifier = Modifier.fillMaxWidth(),
                                    horizontalArrangement = Arrangement.SpaceBetween,
                                ) {
                                    Text("Seu score como responsável", style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                                    Text("${resumo.responsavelScore}", style = MaterialTheme.typography.bodyLarge, fontWeight = FontWeight.Bold, color = MaterialTheme.colorScheme.primary)
                                }
                                Spacer(Modifier.height(Spacing.xs))
                                Text(
                                    "${resumo.responsavelEvidencias} ${if (resumo.responsavelEvidencias == 1) "evidência" else "evidências"} confirmada${if (resumo.responsavelEvidencias == 1) "" else "s"}",
                                    style = MaterialTheme.typography.labelSmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                            // Aviso pré-vencimento: a penalidade de score só
                            // aparece depois de vencer; mostrar antes dá tempo
                            // de quitar a parte da divisão.
                            if (resumo.dividaVencendo.isNotEmpty()) {
                                Spacer(Modifier.height(Spacing.xs))
                                Text(
                                    "Dívida vencendo em até 3 dias",
                                    style = MaterialTheme.typography.labelSmall,
                                    fontWeight = FontWeight.Bold,
                                    color = MaterialTheme.colorScheme.onSurface,
                                )
                                resumo.dividaVencendo.forEach { d ->
                                    Text(
                                        "${d.description} — R$ ${Money.brl(d.valor)} · vence ${com.kavelipay.app.ui.components.formatarData(d.venceEm)} (${d.dono})",
                                        style = MaterialTheme.typography.labelSmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                }
                            }
                        }
                    }
                }
            }

            // 1c. Lembretes fora do ar: selo discreto, não derruba a Home
            //     nem entra no `erro` global (o resto da carga funcionou).
            if (estado.lembretesIndisponiveis) {
                item {
                    KpBadgeNeutra("Lembretes de conta indisponíveis agora")
                }
            }

            // O aviso de saldo demonstrativo saiu daqui: virou uma linha
            // dentro do cartão do saldo, que já traz o selo e o valor. Este
            // bloco repetia os três (selo, frase e valor) num segundo cartão.

            // 2. Fila de ações (LazyRow horizontal)
            item {
                KpFilaAcoes(
                    acoes = listOf(
                        { KpAcaoItem(Icons.Default.Add, "Entrada", aoNovaTransacao) },
                        { KpAcaoItem(Icons.Default.Remove, "Despesa", aoNovaDespesa) },
                        { KpAcaoItem(Icons.Default.QrCode, "Cobrar", aoNovaCharge) },
                        { KpAcaoItem(Icons.Default.SwapHoriz, "Dividir", aoVerDivisoes) },
                    )
                )
            }

            // 2b. Próximas contas — o que vence nos próximos dias.
            //
            // "Contas a pagar" (abaixo) mostra as pendentes; este bloco responde
            // à pergunta que a pessoa abre o app para fazer: "o que vence agora?".
            // Só aparece quando existe alguma coisa vencendo em até 7 dias ou já
            // vencida — sem isso, é um cartão dizendo "nada" que empurra o saldo
            // para fora da dobra.
            estado.contas?.let { contasResponse ->
                val hoje = java.time.LocalDate.now(java.time.ZoneOffset.UTC)
                val proximas = contasResponse.itens
                    .filter { it.status == "PENDING" }
                    .filter {
                        val dias = PrazosConta.diasAte(it.dueDate, hoje) ?: return@filter false
                        dias <= 7
                    }
                    .sortedBy { PrazosConta.parse(it.dueDate) ?: java.time.LocalDate.MAX }

                if (proximas.isNotEmpty()) {
                    item {
                        KpCard(Modifier.fillMaxWidth()) {
                            Column(Modifier.padding(Spacing.md)) {
                                Row(
                                    modifier = Modifier.fillMaxWidth(),
                                    horizontalArrangement = Arrangement.SpaceBetween,
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Text("Próximas contas", style = TituloCard)
                                    KpBadgeNeutra(
                                        if (proximas.size == 1) {
                                            "1 conta"
                                        } else {
                                            "${proximas.size} contas"
                                        },
                                    )
                                }

                                Spacer(Modifier.height(Spacing.sm))

                                proximas.take(4).forEachIndexed { i, conta ->
                                    LinhaProximaConta(conta, hoje)
                                    if (i < proximas.take(4).lastIndex) {
                                        HorizontalDivider(color = MaterialTheme.colorScheme.outline)
                                    }
                                }

                                Spacer(Modifier.height(Spacing.sm))
                                KpBotaoSecundario(
                                    "Ver todas",
                                    onClick = aoVerContas,
                                    modifier = Modifier.fillMaxWidth(),
                                )
                            }
                        }
                    }
                }
            }

            // 3. Contas a pagar (bloco vertical)
            estado.contas?.let { contasResponse ->
                val contas = contasResponse.itens
                val vencidas = contas.count { it.isOverdue }
                val pendentes = contas.filter { it.status == "PENDING" }.take(3)

                item {
                    KpCard(Modifier.fillMaxWidth()) {
                        Column(Modifier.padding(Spacing.md)) {
                            // Header do bloco
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.SpaceBetween,
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Text("Contas a pagar", style = TituloCard)
                                if (vencidas > 0) {
                                    KpBadgeCritico(
                                        texto = if (vencidas == 1) "$vencidas vencida" else "$vencidas vencidas",
                                    )
                                }
                            }

                            Spacer(Modifier.height(Spacing.sm))

                            if (pendentes.isEmpty()) {
                                Text(
                                    "Nenhuma conta em aberto.",
                                    style = MaterialTheme.typography.bodyMedium,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            } else {
                                pendentes.forEachIndexed { i, conta ->
                                    LinhaContaHome(conta) {
                                        if (conta.status == "PENDING") {
                                            KpBotaoSecundario(
                                                texto = "Marcar paga",
                                                onClick = { vm.pagarConta(conta.id, null) },
                                                cor = MaterialTheme.colorScheme.primary,
                                            )
                                        } else {
                                            KpBadgeNeutra(conta.status)
                                        }
                                    }
                                    if (i < pendentes.lastIndex) {
                                        HorizontalDivider(color = MaterialTheme.colorScheme.outline)
                                    }
                                }
                            }

                            Spacer(Modifier.height(Spacing.sm))
                            KpBotaoSecundario("Ver todas", onClick = aoVerContas, modifier = Modifier.fillMaxWidth())
                        }
                    }
                }
            }

            // 4. "Mais" — o que não tem atalho nem aba.
            //
            // Era um carrossel de quatro cartões grandes. Tirando as duas
            // duplicatas sobraram dois, e dois cartões de 280dp num carrossel
            // viram uma faixa enorme para dois links. Virou duas linhas, do
            // mesmo jeito do Perfil — cabe na tela e não esconde o segundo
            // item fora da dobra lateral.
            item {
                KpCard(Modifier.fillMaxWidth()) {
                    Column {
                        Text(
                            "Mais",
                            style = TituloCard,
                            modifier = Modifier.padding(
                                start = Spacing.md,
                                end = Spacing.md,
                                top = Spacing.md,
                                bottom = Spacing.xs,
                            ),
                        )
                        KpMenuRow(
                            icone = Icons.Default.PieChart,
                            rotulo = "Relatório do mês",
                            subtitulo = "Entradas, saídas e para onde foi o dinheiro",
                            onClick = aoVerRelatorio,
                        )
                        HorizontalDivider(color = MaterialTheme.colorScheme.outline.copy(alpha = 0.4f))
                        KpMenuRow(
                            icone = Icons.Default.Savings,
                            rotulo = NomeCaixinha.PLURAL,
                            subtitulo = NomeCaixinha.EXPLICACAO,
                            onClick = aoVerCaixinhas,
                        )
                        HorizontalDivider(color = MaterialTheme.colorScheme.outline.copy(alpha = 0.4f))
                        KpMenuRow(
                            icone = Icons.Default.Label,
                            rotulo = "Categorias",
                            subtitulo = "Classifique entradas e despesas do seu jeito",
                            onClick = aoVerCategorias,
                        )
                        HorizontalDivider(color = MaterialTheme.colorScheme.outline.copy(alpha = 0.4f))
                        KpMenuRow(
                            icone = Icons.Default.DonutSmall,
                            rotulo = "Orçamento",
                            subtitulo = "Teto de gasto por categoria e para o mês",
                            onClick = aoVerOrcamentos,
                        )
                        HorizontalDivider(color = MaterialTheme.colorScheme.outline.copy(alpha = 0.4f))
                        KpMenuRow(
                            icone = Icons.Default.Flag,
                            rotulo = "Metas",
                            subtitulo = "Quanto quer juntar e quanto já guardou",
                            onClick = aoVerMetas,
                        )
                        HorizontalDivider(color = MaterialTheme.colorScheme.outline.copy(alpha = 0.4f))
                        KpMenuRow(
                            icone = Icons.Default.Person,
                            rotulo = "Quem me deve",
                            subtitulo = "Divisões pendentes, agregadas por pessoa",
                            onClick = aoVerDevedores,
                        )
                        HorizontalDivider(color = MaterialTheme.colorScheme.outline.copy(alpha = 0.4f))
                        KpMenuRow(
                            icone = Icons.Default.Storefront,
                            rotulo = "Parceiros",
                            subtitulo = "Vitrine de lojas de terceiros: indicação, não venda",
                            onClick = aoVerParceiros,
                        )
                        HorizontalDivider(color = MaterialTheme.colorScheme.outline.copy(alpha = 0.4f))
                        // Saíram da fila de atalhos para cá: continuam a um
                        // toque, mas deixam de competir com o que é diário.
                        KpMenuRow(
                            icone = Icons.Default.ReceiptLong,
                            rotulo = "Nova conta a pagar",
                            subtitulo = "Boleto, aluguel, assinatura — com data de vencimento",
                            onClick = aoNovaConta,
                        )
                    }
                }
            }

            // 5. Últimos lançamentos
            item {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("Últimos lançamentos", style = TituloCard)
                    // Era `aoVerContas`: o "Ver tudo" do extrato abria a lista
                    // de BOLETOS. Além de errado, era a terceira porta para a
                    // mesma tela na Home.
                    KpBotaoSecundario("Ver tudo", onClick = aoVerHistorico)
                }
            }

            val itens = estado.extrato?.itens.orEmpty()
            if (itens.isEmpty()) {
                item {
                    KpCard(Modifier.fillMaxWidth()) {
                        KpVazio(
                            icone = Icons.Default.SwapHoriz,
                            titulo = "Nada por aqui ainda",
                            descricao = "Registre uma entrada ou despesa para começar.",
                        )
                    }
                }
            } else {
                item {
                    KpCard(Modifier.fillMaxWidth()) {
                        Column(Modifier.padding(horizontal = Spacing.md)) {
                            itens.take(5).forEachIndexed { i, item ->
                                LinhaLancamento(
                                    titulo = item.descricao,
                                    valor = item.valor,
                                    entrada = !item.isSaida,
                                    categoria = item.categoria,
                                )
                                if (i < itens.take(5).lastIndex) {
                                    HorizontalDivider(color = MaterialTheme.colorScheme.outline)
                                }
                            }
                        }
                    }
                }
            }

            item { Spacer(Modifier.height(Spacing.xxl)) }
        }
    }
}

/**
 * Linha de "próxima conta": descrição, valor e **quando** vence.
 *
 * O quando é o centro da linha, não um detalhe: é a única informação que a
 * pessoa abriu o app para ver. Vencida ganha a cor crítica; daqui a 3 dias ou
 * mais fica neutra, porque "vence em 5 dias" não é emergência.
 */
@Composable
private fun LinhaProximaConta(conta: ItemConta, hoje: java.time.LocalDate) {
    val sem = KpTheme.semanticas
    val vencida = PrazosConta.vencidaA(conta.dueDate, hoje)
    val quando = PrazosConta.rotulo(conta.dueDate, hoje)

    Row(
        modifier = Modifier.fillMaxWidth().padding(vertical = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(Spacing.md),
    ) {
        Box(
            modifier = Modifier
                .size(38.dp)
                .clip(RoundedCornerShape(19.dp))
                .background(
                    if (vencida) sem.vencidoFundo else MaterialTheme.colorScheme.surfaceVariant,
                ),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                Icons.Default.ReceiptLong,
                contentDescription = null,
                tint = if (vencida) sem.vencido else MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.size(19.dp),
            )
        }

        Column(Modifier.weight(1f)) {
            Text(
                conta.descricao,
                style = MaterialTheme.typography.bodyLarge,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                quando,
                style = MaterialTheme.typography.labelSmall,
                color = if (vencida) sem.vencido else MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }

        Text(
            "R\$ ${Money.brl(conta.amount)}",
            style = MaterialTheme.typography.bodyLarge.copy(fontWeight = FontWeight.Bold),
            color = if (vencida) sem.vencido else MaterialTheme.colorScheme.onSurface,
        )
    }
}

/** Linha de conta para Home (versão simplificada). */
@Composable
fun LinhaContaHome(conta: ItemConta, trailing: @Composable () -> Unit = {}) {
    val sem = KpTheme.semanticas
    Row(
        modifier = Modifier.fillMaxWidth().padding(vertical = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(Spacing.md),
    ) {
        Box(
            modifier = Modifier
                .size(38.dp)
                .clip(RoundedCornerShape(19.dp))
                .background(if (conta.isOverdue) sem.vencidoFundo else MaterialTheme.colorScheme.surfaceVariant),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                Icons.Default.ReceiptLong,
                contentDescription = null,
                tint = if (conta.isOverdue) sem.vencido else MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.size(19.dp),
            )
        }

        Column(Modifier.weight(1f)) {
            Text(
                conta.descricao,
                style = MaterialTheme.typography.bodyLarge,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                if (conta.isOverdue) "Vencida em ${com.kavelipay.app.ui.components.formatarData(conta.dueDate)}" else "Vence ${com.kavelipay.app.ui.components.formatarData(conta.dueDate)}",
                style = MaterialTheme.typography.labelSmall,
                color = if (conta.isOverdue) sem.vencido else MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }

        Text(
            "R$ ${brl(conta.amount)}",
            style = MaterialTheme.typography.bodyLarge.copy(fontWeight = FontWeight.Bold),
            color = MaterialTheme.colorScheme.onSurface,
        )

        trailing()
    }
}