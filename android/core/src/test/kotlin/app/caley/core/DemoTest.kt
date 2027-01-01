package app.caley.core

import mockwebserver3.Dispatcher
import mockwebserver3.MockResponse
import mockwebserver3.MockWebServer
import mockwebserver3.RecordedRequest
import okhttp3.Request
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith

/** The demo's sign-in, which needs no password: the first is made at once, a later one would be another visitor's copy. */
class DemoTest {
    @Test fun `a demo whose copy has ended is signed out, not entered again unseen`() = MockWebServer().use { web ->
        var there = true
        var entered = 0
        web.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest) = when {
                request.url.encodedPath == "/auth/login" -> { entered++; MockResponse.Builder().addHeader("Set-Cookie", "id=copy$entered; Path=/").body("{}").build() }
                there && request.headers["Cookie"] == "id=copy1" -> MockResponse(body = "{}")
                else -> MockResponse(code = 401)
            }
        }
        web.start()
        val client = Client(MemoryVault(Tokens(web.url("/").toString().trimEnd('/'), demo = true)))
        val ask = { client.execute(Request.Builder().url(client.url("/api/user")).build()).close() }
        ask()
        assertEquals(1, entered)
        there = false
        assertFailsWith<SignedOut> { ask() }
        assertEquals(1, entered)
    }
}
