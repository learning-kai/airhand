package app.airhand.android.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class DirectNetworkTest {
    private val wifi = PhysicalRoute(42, 50, captive = false, cellular = false)
    private val secondWifi = wifi.copy(handle = 17)
    private val cell = PhysicalRoute(12, 35, captive = false, cellular = true)

    @Test
    fun tiesAreDeterministicAndValidationChurnPreservesTheActiveRoute() {
        val networks = listOf(wifi, secondWifi)
        assertEquals(17L, choosePhysicalRoute(networks, null))
        assertEquals(17L, choosePhysicalRoute(networks.reversed(), null))
        assertEquals(42L, choosePhysicalRoute(networks, wifi.handle))
        assertEquals(42L, choosePhysicalRoute(listOf(wifi, secondWifi.copy(score = 65)), wifi.handle))
        assertEquals(17L, choosePhysicalRoute(listOf(wifi, secondWifi.copy(score = 70)), wifi.handle))
    }

    @Test
    fun localWifiWinsOverCellularUnlessItRequiresPortalLogin() {
        assertEquals(42L, choosePhysicalRoute(listOf(wifi, cell), cell.handle))
        val portal = wifi.copy(captive = true, score = 10)
        assertEquals(12L, choosePhysicalRoute(listOf(portal, cell.copy(score = 20)), wifi.handle))
        assertEquals(42L, choosePhysicalRoute(listOf(portal), cell.handle))
    }

    @Test
    fun lostNetworksAreReplacedImmediately() {
        assertEquals(12L, choosePhysicalRoute(listOf(cell), wifi.handle))
        assertNull(choosePhysicalRoute(emptyList(), wifi.handle))
    }
}
