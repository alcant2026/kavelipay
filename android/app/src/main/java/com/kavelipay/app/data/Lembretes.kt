package com.kavelipay.app.data

import android.Manifest
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import androidx.work.CoroutineWorker
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.PeriodicWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import com.kavelipay.app.MainActivity
import com.kavelipay.app.R
import java.util.Calendar
import java.util.concurrent.TimeUnit

/**
 * Lembrete local de contas a vencer.
 *
 * O backend não tem cron nem push: `POST /notifications/generate` é chamado
 * periodicamente pelo WorkManager, que roda mesmo com o app fechado. As
 * notificações já existentes no servidor são deduplicadas aqui por id visto
 * — gerar de novo é idempotente, notificar não é.
 */
internal object Lembretes {
    private const val TRABALHO = "kavelipay_lembretes"
    private const val PREFS = "kavelipay.lembretes"
    private const val CHAVE_VISTAS = "vistas"
    private const val CANAL = "lembretes"
    private const val MAX_VISTAS = 200

    fun agendar(contexto: Context) {
        val pedido = PeriodicWorkRequestBuilder<LembreteWorker>(24, TimeUnit.HOURS)
            .setInitialDelay(
                atrasoAteProximaConsulta(System.currentTimeMillis()),
                TimeUnit.MILLISECONDS,
            )
            .build()
        WorkManager.getInstance(contexto).enqueueUniquePeriodicWork(
            TRABALHO,
            ExistingPeriodicWorkPolicy.KEEP,
            pedido,
        )
    }

    fun cancelar(contexto: Context) {
        WorkManager.getInstance(contexto).cancelUniqueWork(TRABALHO)
        NotificationManagerCompat.from(contexto).cancelAll()
    }

    /**
     * Publica notificações locais para as não lidas ainda não vistas e marca
     * todas as não lidas atuais como vistas. Sem permissão, não publica — mas
     * também marca, para não despejar avisos antigos quando a permissão chegar.
     */
    fun publicar(contexto: Context, naoLidas: List<Notificacao>) {
        val prefs = contexto.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val vistas = prefs.getStringSet(CHAVE_VISTAS, emptySet()).orEmpty().toSet()

        val novas = notificacoesNovas(naoLidas, vistas)
        // Marca tudo o que está não lido agora, inclusive as que passaram do
        // limite: são antigas e não devem aparecer depois como novidade.
        val todas = (vistas + naoLidas.map { it.id }).toList().takeLast(MAX_VISTAS).toSet()
        prefs.edit().putStringSet(CHAVE_VISTAS, todas).apply()

        if (novas.isEmpty() || !podeNotificar(contexto)) return

        criarCanal(contexto)
        novas.forEach { notificar(contexto, it) }
    }

    private fun podeNotificar(contexto: Context): Boolean {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
            ContextCompat.checkSelfPermission(contexto, Manifest.permission.POST_NOTIFICATIONS) !=
            PackageManager.PERMISSION_GRANTED
        ) {
            return false
        }
        return NotificationManagerCompat.from(contexto).areNotificationsEnabled()
    }

    private fun criarCanal(contexto: Context) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        val canal = NotificationChannel(
            CANAL,
            "Lembretes de vencimento",
            NotificationManager.IMPORTANCE_DEFAULT,
        ).apply {
            description = "Avisos de contas a vencer ou já vencidas"
        }
        contexto.getSystemService(NotificationManager::class.java).createNotificationChannel(canal)
    }

    private fun notificar(contexto: Context, notificacao: Notificacao) {
        val intent = Intent(contexto, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
        }
        val pendente = PendingIntent.getActivity(
            contexto,
            notificacao.id.hashCode(),
            intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val texto = notificacao.body.orEmpty()
        val builder = NotificationCompat.Builder(contexto, CANAL)
            .setSmallIcon(R.drawable.ic_notificacao)
            .setContentTitle(notificacao.title)
            .setAutoCancel(true)
            .setContentIntent(pendente)
        if (texto.isNotEmpty()) {
            builder.setContentText(texto)
            builder.setStyle(NotificationCompat.BigTextStyle().bigText(texto))
        }

        NotificationManagerCompat.from(contexto).notify(notificacao.id.hashCode(), builder.build())
    }

    /** Próxima ocorrência das 9h locais; se já passou, amanhã. */
    internal fun atrasoAteProximaConsulta(agoraMs: Long): Long {
        val alvo = Calendar.getInstance().apply {
            timeInMillis = agoraMs
            set(Calendar.HOUR_OF_DAY, 9)
            set(Calendar.MINUTE, 0)
            set(Calendar.SECOND, 0)
            set(Calendar.MILLISECOND, 0)
            if (timeInMillis <= agoraMs) add(Calendar.DAY_OF_YEAR, 1)
        }
        return alvo.timeInMillis - agoraMs
    }
}

internal class LembreteWorker(
    appContext: Context,
    params: WorkerParameters,
) : CoroutineWorker(appContext, params) {
    override suspend fun doWork(): Result {
        val contexto = applicationContext
        val sessao = SessionStore(contexto)
        if (!sessao.autenticado) return Result.success()
        return try {
            ApiClient.configurar(contexto)
            ApiClient.sessao = sessao
            val api = KaveliPayApi(sessao)
            api.gerarNotificacoes()
            val naoLidas = api.notificacoes(somenteNaoLidas = true)
            Lembretes.publicar(contexto, naoLidas)
            Result.success()
        } catch (_: Exception) {
            // Rede fora ou backend dormindo: WorkManager tenta de novo com backoff.
            Result.retry()
        }
    }
}
