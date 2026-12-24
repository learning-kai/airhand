package app.airhand.android.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import java.nio.ByteBuffer

class LauncherBrandImageTest {
    private val repo = File(System.getProperty("airhand.repo") ?: "../..")

    @Test
    fun composeBrandingUsesBitmapInsteadOfTheAdaptiveLauncherResource() {
        val bitmap = File(repo, "android/app/src/main/res/drawable-nodpi/ic_yunshu_brand.png")
        assertTrue("Generated Compose brand bitmap is missing", bitmap.isFile)
        val png = bitmap.readBytes()
        assertEquals(256, ByteBuffer.wrap(png, 16, 4).int)
        assertEquals(256, ByteBuffer.wrap(png, 20, 4).int)

        val composeFiles = listOf(
            "android/app/src/main/java/app/airhand/android/ui/Common.kt",
            "android/app/src/main/java/app/airhand/android/ui/session/PhoneSession.kt",
        )
        val sources = composeFiles.map { File(repo, it).readText() }
        val brandImageReferences = sources.sumOf { source ->
            Regex("R\\.drawable\\.ic_yunshu_brand").findAll(source).count()
        }
        assertEquals(3, brandImageReferences)
        assertTrue(sources.all { "painterResource(R.mipmap.ic_launcher)" !in it })
    }
}
