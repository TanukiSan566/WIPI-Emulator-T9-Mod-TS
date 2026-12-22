// 游戏列表搜索：纯逻辑，不依赖 Android（汉字转拼音由调用方传入）。
// 支持：原文直接匹配（中/英/韩/数字）、拼音全拼与首字母、韩文罗马音与初声、T9 数字键（2=abc … 9=wxyz）。

package com.parkjeongseop.wipi

import java.text.Normalizer

object GameSearch {
    // 韩文音节 → 罗马音（国语罗马字表记法，不做连音变化）
    private val LEAD = "g,kk,n,d,tt,r,m,b,pp,s,ss,,j,jj,ch,k,t,p,h".split(',')
    private val VOWEL = "a,ae,ya,yae,eo,e,yeo,ye,o,wa,wae,oe,yo,u,wo,we,wi,yu,eu,ui,i".split(',')
    private val TAIL = ",k,k,k,n,n,n,t,l,k,m,l,l,l,p,l,m,p,p,t,t,ng,t,t,k,t,p,t".split(',')
    private const val CHOSEONG = "ㄱㄲㄴㄷㄸㄹㅁㅂㅃㅅㅆㅇㅈㅉㅊㅋㅌㅍㅎ"
    private const val T9 = "22233344455566677778889999" // a..z

    // 逐字转拼音读不对的词（游戏名里实际出现的）和 ü 的 v 打法。原读音仍保留，两种都能搜到
    private val READINGS = listOf(
        "音乐" to listOf("yin", "yue"), "长今" to listOf("chang", "jin"), "朴" to listOf("piao"),
        "杰传" to listOf("jie", "zhuan"), "军传" to listOf("jun", "zhuan"), "女" to listOf("nv"), "绿" to listOf("lv"), "旅" to listOf("lv"),
    )

    /** 不参与匹配的内容：开头的 (KTF)/[SKVM]、[版本1]、夹带的长串编号 */
    private fun stripNoise(name: String): String =
        name.replace(Regex("\\[版本\\d+]|\\d{7,}-?|\\(\\s*\\)"), "")
            .replace(Regex("^(\\s*[\\(\\[][^\\)\\]]*[\\)\\]])+"), "")
            .trim().ifEmpty { name }

    /** 归一化：全角转半角、小写、去掉空格和标点；韩文拆成字母（打到一半的音节也能匹配） */
    fun normalize(s: String): String =
        Normalizer.normalize(Normalizer.normalize(s, Normalizer.Form.NFKC).lowercase(), Normalizer.Form.NFD)
            .filter { it.isLetterOrDigit() }

    private fun t9(s: String): String = buildString {
        for (c in s) append(if (c in 'a'..'z') T9[c - 'a'] else c)
    }

    /** 一个名字的各种可匹配形式 */
    private class Form(name: String, pinyin: (Char) -> String?, altReading: Boolean = false) {
        val text: String
        val textNoTag: String // 去掉开头的 (KTF) 之类
        val full: String // 全拼 / 罗马音
        val starts = ArrayList<Int>() // full 里每个字（词）的起点
        val initials: String // 首字母，数字整段保留
        val choseong: String // 韩文初声
        val hangul = name.any { it in '가'..'힣' }

        init {
            val noTag = Normalizer.normalize(stripNoise(name), Normalizer.Form.NFKC)
            val override = HashMap<Int, String>()
            if (altReading) for ((word, reading) in READINGS) {
                var at = noTag.indexOf(word)
                while (at >= 0) {
                    // 单字读音表示整个词只改这几个字
                    reading.forEachIndexed { k, r -> override[at + k] = r }
                    at = noTag.indexOf(word, at + 1)
                }
            }
            text = normalize(name)
            textNoTag = normalize(noTag)
            val f = StringBuilder()
            val ini = StringBuilder()
            val cho = StringBuilder()
            val word = StringBuilder()
            fun token(t: String, wholeInitial: Boolean = false) {
                if (t.isEmpty()) return
                starts.add(f.length)
                f.append(t)
                if (wholeInitial) ini.append(t) else ini.append(t[0])
            }
            fun flush() {
                if (word.isEmpty()) return
                val w = word.toString()
                token(w, wholeInitial = w[0].isDigit())
                word.setLength(0)
            }
            for ((at, c) in noTag.withIndex()) {
                when {
                    c in '가'..'힣' -> {
                        flush()
                        val i = c.code - 0xAC00
                        token(LEAD[i / 588] + VOWEL[i % 588 / 28] + TAIL[i % 28])
                        cho.append(CHOSEONG[i / 588])
                    }
                    c in '\u3400'..'\u9fff' -> {
                        flush()
                        token((override[at] ?: pinyin(c))?.lowercase()?.filter { it in 'a'..'z' }.orEmpty())
                    }
                    c.isLetterOrDigit() -> {
                        // 字母和数字分开成词：FIFA07 → fifa / 07
                        if (word.isNotEmpty() && word.last().isDigit() != c.isDigit()) flush()
                        word.append(c.lowercaseChar())
                    }
                    else -> flush()
                }
            }
            flush()
            full = f.toString()
            initials = ini.toString()
            choseong = normalize(cho.toString())
        }

        private val fullT9 = t9(full)
        private val initialsT9 = t9(initials)

        private fun inOrder(q: String, hay: String): Boolean {
            var i = 0
            for (c in hay) if (i < q.length && c == q[i]) i++
            return i == q.length
        }

        private fun atStart(hay: String, q: String) = starts.any { hay.startsWith(q, it) }

        /** 匹配级别，越小越靠前；null = 不匹配。q 已归一化 */
        fun rank(q: String, digits: Boolean, jamoOnly: Boolean): Int? {
            // 1) 名字里本来就有的文字 / 数字，最优先
            if (textNoTag.startsWith(q) || text.startsWith(q)) return 0
            if (text.contains(q)) return 1
            if (jamoOnly) return if (choseong.startsWith(q)) 2 else if (choseong.contains(q)) 3 else null
            // 2) 拼音 / 罗马音：数字查询按 T9 比较，字母查询直接比较
            val ini = if (digits) initialsT9 else initials
            val all = if (digits) fullT9 else full
            if (ini.startsWith(q)) return 2
            if (all.startsWith(q)) return 3
            if (ini.contains(q)) return 4
            if (atStart(all, q)) return 5
            // 3) 跳字输入汉字：“迷你天国”找得到“迷你游戏天国”
            if (q.length >= 2 && q.all { it in '\u4e00'..'\u9fff' } && inOrder(q, text)) return SCATTERED
            return null
        }
    }

    /** names 的第一个是列表里显示的名字（有译名就是译名），其余是原名、文件名 */
    class Entry(names: List<String>, pinyin: (Char) -> String?) {
        private val forms = ArrayList<Pair<Boolean, Form>>() // (是否显示名, 形式)

        init {
            names.filter { it.isNotBlank() }.distinct().forEachIndexed { i, name ->
                // 译名里夹着韩文原名（堡垒(포트리스)）时，去掉韩文的部分单独算译名匹配
                val variants = mutableListOf(name)
                val core = stripNoise(name)
                if (i == 0 && core.any { it in '\u4e00'..'\u9fff' } && core.any { it in '가'..'힣' }) {
                    variants += name.filterNot { it in '가'..'힣' }
                }
                for (v in variants) {
                    forms.add((i == 0) to Form(v, pinyin))
                    if (READINGS.any { it.first in v }) forms.add((i == 0) to Form(v, pinyin, altReading = true))
                }
            }
        }

        /**
         * 排序分值，越小越靠前。分两组，前一组整体排在后一组前面：
         * 前组 = 显示的名字匹配上了；后组 = 只靠原名 / 文件名匹配，或靠韩文罗马音、初声“撞音”匹配。
         */
        fun rank(q: String, digits: Boolean, jamoOnly: Boolean): Int? =
            forms.mapNotNull { (shown, form) ->
                form.rank(q, digits, jamoOnly)?.let { r ->
                    val behind = !shown || (r in 2 until SCATTERED && form.hangul)
                    if (behind) BEHIND + r else r
                }
            }.minOrNull()
    }

    private const val BEHIND = 100
    private const val SCATTERED = 6

    /**
     * 返回匹配项在 entries 里的下标：译名匹配在前、原名和韩文撞音在后，组内按匹配级别排，同级保持原来的顺序。
     * 用空格隔开的多个词要全部匹配（“三国 2”），按最弱的那个词排。
     */
    fun search(entries: List<Entry>, query: String): List<Int> {
        val words = query.split(Regex("\\s+")).map { normalize(it) }.filter { it.isNotEmpty() }
        if (words.isEmpty()) return entries.indices.toList()
        // 整串去掉空格也试一次：拼音输入法常把 "mao xian" 分开
        val whole = words.joinToString("")
        fun rankOf(e: Entry, q: String): Int? {
            val digits = q.all { it in '0'..'9' }
            // 全是单独的辅音字母（ㄷㅁㅎㅌ）→ 按初声搜索。NFKC 会把它们变成 U+11xx
            val jamoOnly = q.all { it in '\u1100'..'\u1112' }
            return e.rank(q, digits, jamoOnly)
        }
        return entries.indices
            .mapNotNull { i ->
                val each = words.map { rankOf(entries[i], it) }
                val all = if (each.any { it == null }) null else each.maxOf { it!! }
                val joined = if (words.size > 1) rankOf(entries[i], whole) else null
                listOfNotNull(all, joined).minOrNull()?.let { i to it }
            }
            .sortedBy { it.second }
            .map { it.first }
    }
}
