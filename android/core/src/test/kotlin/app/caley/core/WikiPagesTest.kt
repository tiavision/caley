package app.caley.core

import kotlin.test.Test
import kotlin.test.assertEquals

class WikiPagesTest {
    private fun t(id: String, path: String, at: String, by: String = "a") = Trashed(id, path = path, by = by, at = "2026-12-29T$at+00:00")

    @Test fun `pages deleted together are one`() {
        val all = listOf(
            t("1", "plans", "10:00:30"), t("2", "plans/one", "10:00:10"), t("3", "plans/one/deep", "09:59:40"),
            t("4", "plans/other", "09:30:00"), t("5", "plans2/x", "09:29:00"), t("6", "plans/by-b", "09:59:39", "b"),
        )
        assertEquals(listOf(listOf("1", "2", "3"), listOf("4"), listOf("5"), listOf("6")), trashed(all).map { it.ids })
    }

    @Test fun `a page and all below it, those above first`() {
        val tree = Tree(listOf(TreeNode("a"), TreeNode("b", "a"), TreeNode("d", "b"), TreeNode("c", "a"), TreeNode("e")))
        assertEquals(listOf("a", "b", "c", "d"), tree.within("a"))
        assertEquals(listOf("e"), tree.within("e"))
    }
}
