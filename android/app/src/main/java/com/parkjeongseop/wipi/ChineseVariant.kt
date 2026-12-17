// 简体 → 繁体（仅用于代码里内嵌的 tr("中文", "English") 文案；strings.xml 另有专门的繁体资源）。
// 系统语言为繁体中文（zh-Hant / zh-TW / zh-HK / zh-MO）时，把简体文案逐字转换后显示。

package com.parkjeongseop.wipi

import java.util.Locale

private const val S2T_FROM = "与丢两个为么义于从优会体余储儿内写准划则创删务动区单发变台号后启响备复头夹实对导并库应开弹当录态戏户扩拟换据数时显机杀权来标没游溃状独现画盖离种简约线经结给绝统绪缓编网补认议记设证词译该语误说请读调败转软辑过运还这适选里钥错键闪问间随韩页须题齐"
private const val S2T_TO = "與丟兩個爲麼義於從優會體餘儲兒內寫準劃則創刪務動區單發變臺號後啓響備復頭夾實對導並庫應開彈當錄態戲戶擴擬換據數時顯機殺權來標沒遊潰狀獨現畫蓋離種簡約線經結給絕統緒緩編網補認議記設證詞譯該語誤說請讀調敗轉軟輯過運還這適選裏鑰錯鍵閃問間隨韓頁須題齊"

private val S2T: Map<Char, Char> by lazy {
    val map = HashMap<Char, Char>(S2T_FROM.length * 2)
    for (i in S2T_FROM.indices) map[S2T_FROM[i]] = S2T_TO[i]
    map
}

fun isTraditionalChinese(locale: Locale = Locale.getDefault()): Boolean =
    locale.language == "zh" && (locale.script.equals("Hant", ignoreCase = true) || locale.country in setOf("TW", "HK", "MO"))

fun toTraditional(text: String): String {
    val out = StringBuilder(text.length)
    for (c in text) out.append(S2T[c] ?: c)
    return out.toString()
}
