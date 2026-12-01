package org.summit.android

import android.net.Uri
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class MobileBoundaryTest {
    @Test
    fun testExactOrigin() {
        assertTrue(MobileWebView.exactOrigin(Uri.parse("https://summit.invalid")))
        for (url in listOf("http://summit.invalid", "https://summit.invalid:443", "https://summit.invalid.evil", "https://user@summit.invalid", "file:///index.html")) {
            assertFalse(url, MobileWebView.exactOrigin(Uri.parse(url)))
        }
    }

    @Test
    fun testAdapterRejectsUntrustedOperationsAndNeverEchoesArguments() {
        val adapter = MobileAdapter()
        val secret = "credential-must-not-appear"
        val reply = adapter.reply("""{"id":1,"operation":"fetch","args":{"url":"$secret"}}""")!!
        assertEquals("Unsupported request", JSONObject(reply).getString("error"))
        assertFalse(reply.contains(secret))
        assertNull(adapter.reply("""{"id":1,"operation":"getStatus","args":{},"extra":"$secret"}"""))
        assertNull(adapter.reply("x".repeat(16385)))
        assertEquals("Mobile service unavailable", JSONObject(adapter.reply("""{"id":2,"operation":"getStatus","args":{}}""")!!).getString("error"))
    }
}
