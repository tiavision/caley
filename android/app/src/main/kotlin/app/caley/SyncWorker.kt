package app.caley

import android.content.Context
import androidx.work.Constraints
import androidx.work.CoroutineWorker
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.ExistingWorkPolicy
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.PeriodicWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import app.caley.core.Fetched
import java.util.concurrent.TimeUnit

/** Keeps the offline copy fresh while the app is closed, and sends what still waits. */
class SyncWorker(context: Context, params: WorkerParameters) : CoroutineWorker(context, params) {
    override suspend fun doWork(): Result {
        val caley = applicationContext.caley
        if (caley.signedIn.value != SignedIn.YES) return Result.success()
        val all = inputData.getBoolean("all", false)
        if (all) Push.renew(applicationContext)
        val result = if (all) caley.repo.sync() else {
            caley.sendWaiting()
            if (caley.offline.waiting.value.isEmpty()) Fetched.Fresh else Fetched.Offline
        }
        caley.note(result)
        return if (result == Fetched.Offline) Result.retry() else Result.success()
    }

    companion object {
        private val online = Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build()

        fun every(context: Context) = WorkManager.getInstance(context).enqueueUniquePeriodicWork(
            "sync", ExistingPeriodicWorkPolicy.KEEP,
            PeriodicWorkRequestBuilder<SyncWorker>(1, TimeUnit.HOURS).setConstraints(online).setInputData(androidx.work.workDataOf("all" to true)).build(),
        )

        /** sends what waits, once there is a connection */
        fun soon(context: Context) {
            if (context.caley.offline.waiting.value.isEmpty()) return
            WorkManager.getInstance(context).enqueueUniqueWork(
                "send", ExistingWorkPolicy.REPLACE,
                OneTimeWorkRequestBuilder<SyncWorker>().setConstraints(online).setInitialDelay(6, TimeUnit.SECONDS).build(),
            )
        }

        fun stop(context: Context) { WorkManager.getInstance(context).apply { cancelUniqueWork("sync"); cancelUniqueWork("send") } }
    }
}
