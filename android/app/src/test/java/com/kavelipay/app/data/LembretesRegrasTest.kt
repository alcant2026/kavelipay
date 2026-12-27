package com.kavelipay.app.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class LembretesRegrasTest {

    private fun n(id: String) = Notificacao(
        id = id,
        type = "BILL_DUE",
        title = "Conta vence",
        body = "Energia",
        readAt = null,
    )

    @Test
    fun `filtra vistas e mantem a ordem da API`() {
        val lista = listOf(n("a"), n("b"), n("c"))
        val novas = notificacoesNovas(lista, setOf("a", "c"))
        assertEquals(listOf("b"), novas.map { it.id })
    }

    @Test
    fun `limita a cinco e sem duplicatas`() {
        val lista = listOf("a", "b", "c", "d", "e", "f", "a").map(::n)
        val novas = notificacoesNovas(lista, emptySet())
        assertEquals(listOf("a", "b", "c", "d", "e"), novas.map { it.id })
    }

    @Test
    fun `tudo visto nao gera nada`() {
        val lista = listOf(n("a"), n("b"))
        assertTrue(notificacoesNovas(lista, setOf("a", "b")).isEmpty())
    }
}
