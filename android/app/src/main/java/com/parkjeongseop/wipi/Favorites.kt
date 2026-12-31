// 收藏的游戏。按游戏 id 记在设置里，更新游戏包、换译名后仍然有效。
package com.parkjeongseop.wipi

import android.content.Context
import androidx.compose.runtime.mutableStateOf

object Favorites {
    private const val KEY = "favoriteGames"
    private val state = mutableStateOf(emptySet<String>())

    /** 当前收藏的游戏 id；界面读它，收藏变化时自动刷新 */
    val ids: Set<String> get() = state.value

    private fun prefs(context: Context) = context.getSharedPreferences("settings", Context.MODE_PRIVATE)

    fun load(context: Context) {
        state.value = prefs(context).getStringSet(KEY, null)?.toSet() ?: emptySet()
    }

    fun set(context: Context, id: String, favorite: Boolean) {
        val next = if (favorite) ids + id else ids - id
        state.value = next
        prefs(context).edit().putStringSet(KEY, next).apply()
    }
}
