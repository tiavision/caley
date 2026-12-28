package app.caley

import androidx.work.Configuration
import androidx.work.WorkManager
import app.caley.core.MemoryVault

/** The app without the phone's Keystore, which Robolectric does not have, and with the work manager Android would start. */
class TestApp : CaleyApp() {
    override fun vault() = MemoryVault()
    override fun onCreate() {
        if (!WorkManager.isInitialized()) WorkManager.initialize(this, Configuration.Builder().build())
        super.onCreate()
    }
}
