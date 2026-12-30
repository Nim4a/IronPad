package com.nim4a.ironpad

import java.io.ByteArrayOutputStream
import java.nio.charset.StandardCharsets
import java.util.zip.Inflater

/** Text extraction for docx / epub / pdf. Mirrors src/doc.rs on the Windows build. */
object DocExtract {
    fun extract(name: String, bytes: ByteArray): String? {
        val ext = name.substringAfterLast('.', "").lowercase()
        return when (ext) {
            "docx" -> docx(bytes)
            "epub" -> epub(bytes)
            "pdf" -> pdf(bytes)
            else -> null
        }
    }

    private fun docx(bytes: ByteArray): String {
        val xml = zipRead(bytes, "word/document.xml")
            ?: throw IllegalArgumentException("docx: word/document.xml not found")
        return xmlToText(xml, true)
    }

    private fun epub(bytes: ByteArray): String {
        val docs = zipNames(bytes)
            .filter {
                val l = it.lowercase()
                (l.endsWith(".xhtml") || l.endsWith(".html") || l.endsWith(".htm")) && !l.contains("nav.")
            }
            .sorted()
        if (docs.isEmpty()) throw IllegalArgumentException("epub: no HTML content found")
        val out = StringBuilder()
        for (n in docs) {
            val raw = zipRead(bytes, n) ?: continue
            val t = xmlToText(raw, false).trim()
            if (t.isNotEmpty()) {
                if (out.isNotEmpty()) out.append("\n\n")
                out.append(t)
            }
        }
        if (out.isEmpty()) throw IllegalArgumentException("epub: content is empty")
        return out.toString()
    }

    private fun pdf(bytes: ByteArray): String {
        val head = String(bytes, 0, minOf(4, bytes.size), StandardCharsets.ISO_8859_1)
        if (head != "%PDF") throw IllegalArgumentException("pdf: not a PDF file")
        val out = StringBuilder()
        var i = 0
        while (true) {
            val pos = indexOf(bytes, "stream".toByteArray(), i) ?: break
            var s = pos + 6
            if (s < bytes.size && bytes[s] == '\r'.code.toByte()) s++
            if (s < bytes.size && bytes[s] == '\n'.code.toByte()) s++
            val end = indexOf(bytes, "endstream".toByteArray(), s) ?: break
            val data = bytes.copyOfRange(s, end)
            i = end + 9
            val hasBT = indexOf(data, "BT".toByteArray(), 0) != null
            val hasTj = indexOf(data, "Tj".toByteArray(), 0) != null || indexOf(data, "TJ".toByteArray(), 0) != null
            if (!(hasBT && hasTj)) continue
            val decoded = try {
                try {
                    val inf = Inflater()
                    inf.setInput(data)
                    val bo = ByteArrayOutputStream()
                    val buf = ByteArray(8192)
                    while (!inf.finished()) {
                        val n = inf.inflate(buf)
                        if (n == 0 && inf.needsInput()) break
                        bo.write(buf, 0, n)
                    }
                    inf.end()
                    bo.toByteArray()
                } catch (_: Exception) {
                    val inf = Inflater(true)
                    inf.setInput(data)
                    val bo = ByteArrayOutputStream()
                    val buf = ByteArray(8192)
                    while (!inf.finished()) {
                        val n = inf.inflate(buf)
                        if (n == 0 && inf.needsInput()) break
                        bo.write(buf, 0, n)
                    }
                    inf.end()
                    bo.toByteArray()
                }
            } catch (_: Exception) {
                data
            }
            val page = pdfContentText(decoded).trim()
            if (page.isNotEmpty()) {
                if (out.isNotEmpty()) out.append("\n\n")
                out.append(page)
            }
        }
        if (out.isEmpty()) throw IllegalArgumentException("pdf: no extractable text (scanned or compressed streams)")
        return out.toString()
    }

    private fun pdfContentText(c: ByteArray): String {
        val out = StringBuilder()
        var i = 0
        while (i < c.size) {
            when (c[i].toInt().toChar()) {
                '(' -> {
                    i++
                    var depth = 1
                    val raw = ByteArrayOutputStream()
                    while (i < c.size) {
                        val ch = c[i].toInt().toChar()
                        if (ch == '\\' && i + 1 < c.size) {
                            val n = c[i + 1].toInt().toChar()
                            when (n) {
                                'n' -> raw.write('\n'.code)
                                'r' -> raw.write('\r'.code)
                                't' -> raw.write('\t'.code)
                                'b' -> raw.write(8)
                                in '0'..'7' -> {
                                    var v = 0
                                    var k = 0
                                    while (k < 3 && i + 1 + k < c.size && c[i + 1 + k].toInt().toChar() in '0'..'7') {
                                        v = v * 8 + (c[i + 1 + k].toInt().toChar() - '0')
                                        k++
                                    }
                                    i += k - 1
                                    raw.write(v and 0xff)
                                }
                                else -> raw.write(n.code)
                            }
                            i += 2
                        } else if (ch == '(') {
                            depth++
                            raw.write('('.code)
                            i++
                        } else if (ch == ')') {
                            depth--
                            i++
                            if (depth == 0) break
                            raw.write(')'.code)
                        } else {
                            raw.write(c[i].toInt() and 0xff)
                            i++
                        }
                    }
                    out.append(pdfBytesToString(raw.toByteArray()))
                }
                '<' -> {
                    if (i + 1 < c.size && c[i + 1].toInt().toChar() == '<') { i++; continue }
                    i++
                    val nib = StringBuilder()
                    while (i < c.size && c[i].toInt().toChar() != '>') {
                        val ch = c[i].toInt().toChar()
                        if (ch in '0'..'9' || ch in 'a'..'f' || ch in 'A'..'F') nib.append(ch)
                        i++
                    }
                    i++
                    val raw = ByteArrayOutputStream()
                    var k = 0
                    while (k + 1 < nib.length) {
                        raw.write(nib.substring(k, k + 2).toInt(16))
                        k += 2
                    }
                    out.append(pdfBytesToString(raw.toByteArray()))
                }
                'T' -> {
                    val op = if (i + 1 < c.size) String(c, i, 2, StandardCharsets.ISO_8859_1) else ""
                    if (op == "T*" || op == "Td" || op == "TD" || op == "Tm") {
                        if (!out.endsWith("\n")) out.append('\n')
                    }
                    i++
                }
                else -> i++
            }
        }
        return out.toString()
    }

    private fun pdfBytesToString(raw: ByteArray): String {
        if (raw.size >= 2 && raw.size % 2 == 0 && raw[0].toInt() == 0xfe && raw[1].toInt() == 0xff) {
            return String(raw, 2, raw.size - 2, StandardCharsets.UTF_16BE)
        }
        return String(raw, StandardCharsets.UTF_8)
    }

    private fun xmlToText(xml: String, docxMode: Boolean): String {
        val out = StringBuilder()
        var inTag = false
        val tag = StringBuilder()
        var i = 0
        while (i < xml.length) {
            val c = xml[i]
            if (inTag) {
                if (c == '>') {
                    inTag = false
                    val t = tag.toString().trim().lowercase()
                    val name = t.trimStart('/').split(Regex("\\s+")).firstOrNull()?.trimEnd('/') ?: ""
                    if (docxMode) {
                        when (name) {
                            "w:p", "w:tr" -> out.append('\n')
                            "w:tab" -> out.append('\t')
                            "w:br" -> out.append('\n')
                        }
                    } else if (name in setOf("p", "div", "br", "h1", "h2", "h3", "h4", "li", "tr")) {
                        out.append('\n')
                    }
                    tag.setLength(0)
                } else {
                    tag.append(c)
                }
                i++
                continue
            }
            if (c == '<') { inTag = true; i++; continue }
            if (c == '&') {
                val end = xml.indexOf(';', i + 1)
                if (end > i && end - i <= 12) {
                    out.append(decodeEntity(xml.substring(i + 1, end)))
                    i = end + 1
                } else {
                    out.append(c); i++
                }
            } else {
                out.append(c); i++
            }
        }
        val cleaned = StringBuilder()
        var blank = 0
        for (line in out.toString().split('\n')) {
            val l = line.trimEnd()
            if (l.isBlank()) {
                blank++
                if (blank > 1) continue
            } else {
                blank = 0
            }
            cleaned.append(l).append('\n')
        }
        return cleaned.toString()
    }

    private fun decodeEntity(e: String): String = when (e) {
        "amp" -> "&"
        "lt" -> "<"
        "gt" -> ">"
        "quot" -> "\""
        "apos" -> "'"
        "nbsp" -> " "
        else -> if (e.startsWith("#")) {
            val n = if (e.startsWith("#x") || e.startsWith("#X")) e.substring(2).toIntOrNull(16) else e.substring(1).toIntOrNull()
            if (n != null && n in 0..0x10FFFF) String(Character.toChars(n)) else ""
        } else ""
    }

    private fun indexOf(h: ByteArray, n: ByteArray, from: Int): Int? {
        if (n.isEmpty() || h.size - from < n.size) return null
        var i = from
        outer@ while (i <= h.size - n.size) {
            for (j in n.indices) {
                if (h[i + j] != n[j]) { i++; continue@outer }
            }
            return i
        }
        return null
    }

    // ---------- ZIP ----------

    private fun u16(b: ByteArray, o: Int): Int = (b[o].toInt() and 0xff) or ((b[o + 1].toInt() and 0xff) shl 8)
    private fun u32(b: ByteArray, o: Int): Long =
        (b[o].toLong() and 0xff) or ((b[o + 1].toLong() and 0xff) shl 8) or
            ((b[o + 2].toLong() and 0xff) shl 16) or ((b[o + 3].toLong() and 0xff) shl 24)

    private data class Entry(val name: String, val data: Int, val csize: Int, val method: Int)

    private fun zipEntries(b: ByteArray): List<Entry> {
        val out = ArrayList<Entry>()
        var i = 0
        while (i + 30 <= b.size) {
            if (u32(b, i) != 0x04034b50L) { i++; continue }
            val method = u16(b, i + 8)
            val csize = u32(b, i + 18)
            val nlen = u16(b, i + 26)
            val elen = u16(b, i + 28)
            val name = String(b, i + 30, nlen, StandardCharsets.UTF_8)
            val data = i + 30 + nlen + elen
            if (csize == 0xffffffffL || data + csize > b.size) break
            out.add(Entry(name, data, csize.toInt(), method))
            i = data + csize.toInt()
        }
        return out
    }

    private fun zipNames(b: ByteArray): List<String> = zipEntries(b).map { it.name }

    private fun zipRead(b: ByteArray, name: String): String? {
        val e = zipEntries(b).firstOrNull { it.name == name } ?: return null
        val raw = b.copyOfRange(e.data, e.data + e.csize)
        val buf = when (e.method) {
            0 -> raw
            8 -> {
                val inf = Inflater(true)
                inf.setInput(raw)
                val bo = ByteArrayOutputStream()
                val tmp = ByteArray(8192)
                try {
                    while (!inf.finished()) {
                        val n = inf.inflate(tmp)
                        if (n == 0 && inf.needsInput()) break
                        bo.write(tmp, 0, n)
                    }
                } finally { inf.end() }
                bo.toByteArray()
            }
            else -> return null
        }
        return String(buf, StandardCharsets.UTF_8)
    }
}
