package app.airhand.android.ui.session

import app.airhand.android.core.OsKind

/** Shared UI and dispatch gate for remote desktop power controls. */
internal object PowerEligibility {
    fun supportsHost(os: OsKind): Boolean = os == OsKind.WINDOWS || os == OsKind.MAC

    fun canSend(
        os: OsKind,
        paired: Boolean,
        live: Boolean,
        monitorMode: Boolean,
        viewOnly: Boolean,
        supportsPower: Boolean,
    ): Boolean = paired && supportsHost(os) && supportsPower && live && !monitorMode && !viewOnly
}
