package com.kavelipay.app.data

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Test

/** Resposta parcial/inesperada não pode derrubar o parser (regra: `opt*`). */
class ModelsParciaisTest {

    @Test
    fun `historico com item vazio usa defaults`() {
        val h = JSONObject("""{"items":[{}]}""").paraHistorico()
        assertEquals(1, h.itens.size)
        assertEquals("", h.itens[0].kind)
        assertEquals("", h.itens[0].title)
        assertEquals("0.00", h.itens[0].amount)
    }

    @Test
    fun `sessao sem campos usa defaults`() {
        val s = JSONObject("{}").paraSessao()
        assertEquals("", s.id)
        assertEquals("", s.createdAt)
        assertEquals("", s.expiresAt)
    }
}
