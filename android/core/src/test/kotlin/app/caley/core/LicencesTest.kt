package app.caley.core

import java.io.File
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

class LicencesTest {
    @Test fun `each library once, with a text`() {
        val one = """[{"name":"b","licence":"The Apache Software License, Version 2.0","text":""},{"name":"a","licence":"MIT License","text":""}]"""
        val two = """[{"name":"a","licence":"MIT","text":"Copyright A"}]"""
        assertEquals(listOf(Licence("a", "MIT", "Copyright A"), Licence("b", "Apache 2.0", "the text")), licences(listOf(one, two), "the text"))
    }

    @Test fun `every library of the app has its licence's text`() {
        val assets = File("../app/src/main/assets")
        val lists = assets.walk().filter { it.name == "licences.json" || it.parentFile.name == "licences" && it.extension == "json" }.map { it.readText() }.toList()
        assertEquals(6, lists.size)
        val all = licences(lists, File(assets, "licences/apache-2.0.txt").readText())
        for (l in all) assertTrue(l.licence.isNotBlank() && l.text.length > 20, l.name)
        assertTrue(all.any { it.name == "openpgp" } && all.any { it.name == "com.squareup.okhttp3" })
    }
}
