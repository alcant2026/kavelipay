package com.kavelipay.app.ui.screens

import org.junit.Assert.assertEquals
import org.junit.Test

class NovaSplitRegrasTest {
    @Test
    fun linhaVaziaNaoEntraNaDivisao() {
        val partes = listOf(
            Parede("juliana", "50"),
            Parede("", ""),
        )
        assertEquals(listOf(Parede("juliana", "50")), partesPreenchidas(partes))
    }

    @Test
    fun variasPartesPreenchidasSaoMantidas() {
        val partes = listOf(
            Parede("Ana", "25.00", "ana@teste.com"),
            Parede("Bruno", "25.00"),
            Parede("", ""),
        )
        assertEquals(2, partesPreenchidas(partes).size)
    }

    @Test
    fun somaDecimalIgnoraEspacos() {
        assertEquals("50.00", somaDecimal(listOf("25.00", " ", "25.00")).toString())
    }
}
