package com.kavelipay.app.data

internal const val LIMITE_LEMBRETES = 5

/**
 * Lembretes que ainda não viraram notificação local neste aparelho.
 *
 * A API já devolve as não lidas mais recentes primeiro; o limite evita uma
 * enxurrada de notificações na primeira execução do worker. `distinctBy`
 * porque a mesma notificação pode reaparecer se uma chamada anterior falhou
 * no meio.
 */
internal fun notificacoesNovas(
    naoLidas: List<Notificacao>,
    vistas: Set<String>,
    limite: Int = LIMITE_LEMBRETES,
): List<Notificacao> = naoLidas
    .asSequence()
    .filter { it.id !in vistas }
    .distinctBy { it.id }
    .take(limite)
    .toList()
