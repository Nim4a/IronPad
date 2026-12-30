package com.nim4a.ironpad

import java.io.ByteArrayOutputStream
import java.nio.charset.StandardCharsets
import java.util.zip.Inflater

/** PDF object parser and page-text extractor. Mirrors src/pdfread.rs on the Windows build. */
internal object PdfReader {
    class Obj(val dict: List<Pair<String, ByteArray>>, val stream: ByteArray?) {
        fun get(k: String): ByteArray? = dict.firstOrNull { it.first == k }?.second
        fun name(k: String): String? {
            val v = trim(get(k)) ?: return null
            if (v.isEmpty() || v[0] != '/'.code.toByte()) return null
            return String(v, 1, v.size - 1, StandardCharsets.ISO_8859_1)
        }
        fun isType(t: String) = name("Type") == t
        fun refTo(k: String): Int? = parseRef(get(k))
    }

    private fun isWs(b: Byte) = b == ' '.code.toByte() || b == '\n'.code.toByte() || b == '\r'.code.toByte() ||
        b == '\t'.code.toByte() || b == 0x0c.toByte() || b == 0.toByte()

    private fun isDelim(b: Byte): Boolean {
        val c = b.toInt().toChar()
        return isWs(b) || c == '/' || c == '<' || c == '>' || c == '[' || c == ']' || c == '(' || c == ')' || c == '{' || c == '}'
    }

    private fun trim(v: ByteArray?): ByteArray? {
        if (v == null) return null
        var a = 0
        var b = v.size
        while (a < b && isWs(v[a])) a++
        while (b > a && isWs(v[b - 1])) b--
        return if (a == 0 && b == v.size) v else v.copyOfRange(a, b)
    }

    private fun parseRef(v: ByteArray?): Int? {
        val t = trim(v) ?: return null
        val s = String(t, StandardCharsets.ISO_8859_1).trim()
        val parts = s.split(Regex("\\s+"))
        if (parts.size != 3 || parts[2] != "R") return null
        return parts[0].toIntOrNull()
    }

    private fun skipDict(b: ByteArray, start: Int): Int? {
        if (start + 1 >= b.size || b[start] != '<'.code.toByte() || b[start + 1] != '<'.code.toByte()) return null
        var i = start + 2
        var depth = 1
        while (i + 1 < b.size) {
            if (b[i] == '<'.code.toByte() && b[i + 1] == '<'.code.toByte()) {
                depth++; i += 2
            } else if (b[i] == '>'.code.toByte() && b[i + 1] == '>'.code.toByte()) {
                depth--; i += 2
                if (depth == 0) return i
            } else i++
        }
        return null
    }

    private fun parseDict(body: ByteArray): List<Pair<String, ByteArray>> {
        val out = ArrayList<Pair<String, ByteArray>>()
        val n = body.size
        var i = 0
        while (i < n) {
            while (i < n && isWs(body[i])) i++
            if (i >= n) break
            if (body[i] != '/'.code.toByte()) { i++; continue }
            val ks = i + 1
            i = ks
            while (i < n && !isDelim(body[i])) i++
            val key = String(body, ks, i - ks, StandardCharsets.ISO_8859_1)
            val vstart = i
            while (i < n && isWs(body[i])) i++
            if (i >= n) { out.add(key to body.copyOfRange(vstart, i)); break }
            when (body[i].toInt().toChar()) {
                '<' -> {
                    if (i + 1 < n && body[i + 1] == '<'.code.toByte()) {
                        i = skipDict(body, i) ?: n
                    } else {
                        while (i < n && body[i] != '>'.code.toByte()) i++
                        if (i < n) i++
                    }
                }
                '[' -> {
                    var depth = 0
                    while (i < n) {
                        val c = body[i].toInt().toChar()
                        if (c == '[') depth++
                        if (c == ']') { depth--; if (depth == 0) { i++; break } }
                        i++
                    }
                }
                '(' -> {
                    i++
                    var d = 1
                    while (i < n && d > 0) {
                        val c = body[i].toInt().toChar()
                        if (c == '\\') i++
                        else if (c == '(') d++
                        else if (c == ')') d--
                        i++
                    }
                }
                '/' -> {
                    i++
                    while (i < n && !isDelim(body[i])) i++
                }
                else -> {
                    val first = i
                    fun tokEnd(from: Int): Int {
                        var j = from
                        while (j < n && !isDelim(body[j])) j++
                        return j
                    }
                    i = tokEnd(i)
                    val t1 = String(body, first, i - first, StandardCharsets.ISO_8859_1)
                    if (t1.isNotEmpty() && t1.all { it.isDigit() }) {
                        val save = i
                        var j = i
                        while (j < n && isWs(body[j])) j++
                        val g0 = j
                        j = tokEnd(j)
                        val gen = String(body, g0, j - g0, StandardCharsets.ISO_8859_1)
                        if (gen.isNotEmpty() && gen.all { it.isDigit() }) {
                            var k = j
                            while (k < n && isWs(body[k])) k++
                            if (k < n && body[k] == 'R'.code.toByte() && (k + 1 >= n || isDelim(body[k + 1]))) {
                                i = k + 1
                            } else i = save
                        } else i = save
                    }
                }
            }
            out.add(key to (trim(body.copyOfRange(vstart, i)) ?: ByteArray(0)))
        }
        return out
    }

    private fun findSeq(h: ByteArray, needle: ByteArray, from: Int): Int {
        if (needle.isEmpty() || h.size - from < needle.size) return -1
        outer@ for (i in from..h.size - needle.size) {
            for (j in needle.indices) if (h[i + j] != needle[j]) continue@outer
            return i
        }
        return -1
    }

    private fun after(h: ByteArray, needle: ByteArray, from: Int): Int {
        val p = findSeq(h, needle, from)
        return if (p < 0) -1 else p + needle.size
    }

    private fun ascii(s: String) = s.toByteArray(StandardCharsets.ISO_8859_1)

    fun parseObjects(bytes: ByteArray): Map<Int, Obj> {
        val objs = HashMap<Int, Obj>()
        var i = 0
        while (i + 3 < bytes.size) {
            val c = bytes[i].toInt().toChar()
            if (c !in '0'..'9') { i++; continue }
            val ns = i
            while (i < bytes.size && bytes[i].toInt().toChar() in '0'..'9') i++
            val num = String(bytes, ns, i - ns, StandardCharsets.ISO_8859_1).toIntOrNull() ?: continue
            var j = i
            while (j < bytes.size && isWs(bytes[j])) j++
            val gs = j
            while (j < bytes.size && bytes[j].toInt().toChar() in '0'..'9') j++
            if (j == gs) continue
            while (j < bytes.size && isWs(bytes[j])) j++
            if (findSeq(bytes, ascii("obj"), j) != j) { i = gs; continue }
            var bodyStart = j + 3
            while (bodyStart < bytes.size && isWs(bytes[bodyStart])) bodyStart++
            var dict: List<Pair<String, ByteArray>> = emptyList()
            var dictEnd = bodyStart
            if (bodyStart + 1 < bytes.size && bytes[bodyStart] == '<'.code.toByte() && bytes[bodyStart + 1] == '<'.code.toByte()) {
                val e = skipDict(bytes, bodyStart)
                if (e != null) {
                    dictEnd = e
                    dict = parseDict(bytes.copyOfRange(bodyStart + 2, e - 2))
                }
            }
            var k = dictEnd
            while (k < bytes.size && isWs(bytes[k])) k++
            var stream: ByteArray? = null
            var objEnd: Int
            if (findSeq(bytes, ascii("stream"), k) == k) {
                var s = k + 6
                if (s < bytes.size && bytes[s] == '\r'.code.toByte()) s++
                if (s < bytes.size && bytes[s] == '\n'.code.toByte()) s++
                var e: Int? = null
                val lenVal = dict.firstOrNull { it.first == "Length" }?.second
                val len = lenVal?.let { String(trim(it)!!, StandardCharsets.ISO_8859_1).trim().toIntOrNull() }
                if (len != null && s + len <= bytes.size) {
                    var t = s + len
                    while (t < bytes.size && (bytes[t] == '\r'.code.toByte() || bytes[t] == '\n'.code.toByte())) t++
                    if (findSeq(bytes, ascii("endstream"), t) == t) e = s + len
                }
                val eend = e ?: run {
                    val r = after(bytes, ascii("endstream"), s)
                    if (r < 0) bytes.size else r - 9
                }
                stream = bytes.copyOfRange(s, minOf(eend, bytes.size))
                objEnd = after(bytes, ascii("endstream"), eend).let { if (it < 0) bytes.size else it }
            } else {
                objEnd = dictEnd
            }
            val eo = after(bytes, ascii("endobj"), objEnd)
            if (eo > 0 && eo - objEnd <= 64 + 6) objEnd = eo
            objs[num] = Obj(dict, stream)
            i = maxOf(objEnd, bodyStart)
        }
        // expand object streams
        val extra = ArrayList<Pair<Int, Obj>>()
        for (o in objs.values) {
            if (!o.isType("ObjStm")) continue
            val st = o.stream ?: continue
            val dec = try { decodeStream(o, st) } catch (_: Exception) { continue }
            val n = String(trim(o.get("N") ?: continue)!!, StandardCharsets.ISO_8859_1).trim().toIntOrNull() ?: continue
            val first = String(trim(o.get("First") ?: continue)!!, StandardCharsets.ISO_8859_1).trim().toIntOrNull() ?: continue
            val head = String(dec, 0, minOf(first, dec.size), StandardCharsets.ISO_8859_1).trim().split(Regex("\\s+"))
            val nums = ArrayList<Pair<Int, Int>>()
            var x = 0
            while (x + 1 < head.size && nums.size < n) {
                val on = head[x].toIntOrNull()
                val off = head[x + 1].toIntOrNull()
                if (on != null && off != null) nums.add(on to off)
                x += 2
            }
            for (idx in nums.indices) {
                val (on, off) = nums[idx]
                val s = first + off
                val e = if (idx + 1 < nums.size) first + nums[idx + 1].second else dec.size
                if (s >= e || e > dec.size) continue
                val body = dec.copyOfRange(s, e)
                val d = if (body.size >= 2 && body[0] == '<'.code.toByte() && body[1] == '<'.code.toByte())
                    skipDict(body, 0)?.let { parseDict(body.copyOfRange(2, it - 2)) } ?: emptyList() else emptyList()
                extra.add(on to Obj(d, null))
            }
        }
        for ((n, o) in extra) if (!objs.containsKey(n)) objs[n] = o
        return objs
    }

    fun inflate(data: ByteArray): ByteArray {
        // raw DEFLATE (RFC 1951); caller strips the zlib header for PDF FlateDecode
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
        return bo.toByteArray()
    }

    fun decodeStream(o: Obj, data: ByteArray): ByteArray {
        val fv = trim(o.get("Filter")) ?: return data
        val names = ArrayList<String>()
        val s = String(fv, StandardCharsets.ISO_8859_1)
        if (s.startsWith("/")) names.add(s.substring(1).trim())
        else if (s.startsWith("[")) {
            Regex("/\\w+").findAll(s).forEach { names.add(it.value.substring(1)) }
        }
        var cur = data
        for (n in names) {
            when (n) {
                "FlateDecode", "Fl" -> {
                    val body = if (cur.size >= 2 && (cur[0].toInt() and 0x0f) == 8 && (((cur[0].toInt() and 0xff) shl 8) or (cur[1].toInt() and 0xff)) % 31 == 0)
                        cur.copyOfRange(2, cur.size) else cur
                    cur = inflate(body)
                }
                "ASCIIHexDecode", "AHx" -> {
                    val sb = StringBuilder()
                    for (b in cur) { val ch = b.toInt().toChar(); if (ch == '>') break; if (ch.isDigit() || ch in 'a'..'f' || ch in 'A'..'F') sb.append(ch) }
                    val out = ByteArrayOutputStream()
                    var k = 0
                    while (k + 1 < sb.length) { out.write(sb.substring(k, k + 2).toInt(16)); k += 2 }
                    cur = out.toByteArray()
                }
                "ASCII85Decode", "A85" -> cur = ascii85(cur)
            }
        }
        return cur
    }

    private fun ascii85(d: ByteArray): ByteArray {
        val out = ByteArrayOutputStream()
        var tup = LongArray(5)
        var n = 0
        var start = 0
        if (d.size >= 2 && d[0] == '<'.code.toByte() && d[1] == '~'.code.toByte()) start = 2
        for (i in start until d.size) {
            val c = d[i].toInt() and 0xff
            if (c == '~'.code) break
            if (c == ' '.code || c == '\n'.code || c == '\r'.code || c == '\t'.code) continue
            if (c == 'z'.code && n == 0) { out.write(byteArrayOf(0, 0, 0, 0)); continue }
            if (c < '!'.code || c > 'u'.code) continue
            tup[n] = (c - '!'.code).toLong()
            n++
            if (n == 5) {
                var v = 0L
                for (t in tup) v = v * 85 + t
                out.write(byteArrayOf((v shr 24).toByte(), (v shr 16).toByte(), (v shr 8).toByte(), v.toByte()))
                n = 0
            }
        }
        if (n > 1) {
            for (k in n until 5) tup[k] = 84
            var v = 0L
            for (t in tup) v = v * 85 + t
            val b = byteArrayOf((v shr 24).toByte(), (v shr 16).toByte(), (v shr 8).toByte(), v.toByte())
            out.write(b, 0, n - 1)
        }
        return out.toByteArray()
    }

    class Font(val cmap: Map<Int, String>, val width: Int) {
        fun decode(bytes: ByteArray): String {
            if (bytes.size >= 2 && bytes.size % 2 == 0 && bytes[0].toInt() == 0xFE && bytes[1].toInt() == 0xFF &&
                (width != 2 || cmap.isEmpty())) {
                return String(bytes, 2, bytes.size - 2, StandardCharsets.UTF_16BE)
            }
            val sb = StringBuilder()
            if (width == 2) {
                var i = 0
                while (i + 1 < bytes.size) {
                    val code = ((bytes[i].toInt() and 0xff) shl 8) or (bytes[i + 1].toInt() and 0xff)
                    cmap[code]?.let { sb.append(it) }
                    i += 2
                }
            } else {
                for (b in bytes) {
                    val code = b.toInt() and 0xff
                    val m = cmap[code]
                    if (m != null) sb.append(m) else sb.append(code.toChar())
                }
            }
            return sb.toString()
        }
    }

    private fun parseCmap(text: String): Map<Int, String> {
        val m = HashMap<Int, String>()
        var rest = text
        while (true) {
            val p = rest.indexOf("beginbfchar")
            if (p < 0) break
            val body = rest.substring(p + 11)
            val end = body.indexOf("endbfchar").let { if (it < 0) body.length else it }
            val b = body.substring(0, end)
            val re = Regex("<([0-9A-Fa-f]+)>\\s*<([0-9A-Fa-f]+)>")
            for (mt in re.findAll(b)) {
                val code = mt.groupValues[1].toIntOrNull(16) ?: continue
                val hex = mt.groupValues[2]
                val dst = StringBuilder()
                var k = 0
                while (k + 4 <= hex.length) {
                    hex.substring(k, k + 4).toIntOrNull(16)?.let { dst.append(it.toChar()) }
                    k += 4
                }
                if (dst.isNotEmpty()) m.putIfAbsent(code, dst.toString())
            }
            rest = rest.substring(p + 11)
            val q = rest.indexOf("endbfchar")
            rest = if (q < 0) "" else rest.substring(q + 9)
        }
        rest = text
        while (true) {
            val p = rest.indexOf("beginbfrange")
            if (p < 0) break
            val body = rest.substring(p + 12)
            val end = body.indexOf("endbfrange").let { if (it < 0) body.length else it }
            val b = body.substring(0, end)
            val re = Regex("<([0-9A-Fa-f]+)>\\s*<([0-9A-Fa-f]+)>\\s*<([0-9A-Fa-f]+)>")
            for (mt in re.findAll(b)) {
                val lo = mt.groupValues[1].toIntOrNull(16) ?: continue
                val hi = mt.groupValues[2].toIntOrNull(16) ?: continue
                val base = mt.groupValues[3].toIntOrNull(16) ?: continue
                if (hi >= lo && hi - lo < 65536) { for (k in lo..hi) m.putIfAbsent(k, (base + (k - lo)).toChar().toString()) }
            }
            rest = rest.substring(p + 12)
            val q = rest.indexOf("endbfrange")
            rest = if (q < 0) "" else rest.substring(q + 10)
        }
        return m
    }

    private fun pageFonts(objs: Map<Int, Obj>, resources: Obj): Map<String, Font> {
        val out = HashMap<String, Font>()
        val fv = trim(resources.get("Font")) ?: return out
        val entries: List<Pair<String, ByteArray>> = if (fv.size >= 2 && fv[0] == '<'.code.toByte()) {
            parseDict(fv.copyOfRange(2, fv.size - 2))
        } else {
            val r = parseRef(fv) ?: return out
            objs[r]?.dict ?: return out
        }
        for (entry in entries) {
            val name = entry.first
            val val_ = entry.second
            val fref = parseRef(val_) ?: continue
            val fo = objs[fref] ?: continue
            val isCid = fo.name("Subtype") == "Type0"
            var cmap: Map<Int, String> = emptyMap()
            val tu = fo.refTo("ToUnicode")
            if (tu != null) {
                val cu = objs[tu]
                if (cu?.stream != null) {
                    val dec = try { decodeStream(cu, cu.stream) } catch (_: Exception) { null }
                    if (dec != null) cmap = parseCmap(String(dec, StandardCharsets.ISO_8859_1))
                }
            }
            out[name] = Font(cmap, if (isCid) 2 else 1)
        }
        return out
    }

    class Block(var x: Float, var y: Float) {
        val text = StringBuilder()
    }

    private fun pageText(content: ByteArray, fonts: Map<String, Font>): String =
        pageCollect(content, fonts).first

    // Stream-order text plus every positioned BT...ET block (Tm/Td/T* give x/y),
    // mirroring pdf_page_text_collect in src/pdfread.rs.
    private fun pageCollect(content: ByteArray, fonts: Map<String, Font>): Pair<String, ArrayList<Block>> {
        val out = StringBuilder()
        val blocks = ArrayList<Block>()
        var block: Block? = null
        var cur: String? = null
        var lastName: String? = null
        val buf = ByteArrayOutputStream()
        var lastMove = false
        var curX = 0f
        var curY = 0f
        var leading = 0f
        val nums = ArrayList<Float>()
        fun place() {
            val b = block ?: return
            if (b.text.isEmpty()) { b.x = curX; b.y = curY }
        }
        fun addNum(v: Float) {
            nums.add(v)
            if (nums.size > 8) nums.removeAt(0)
        }
        fun flush() {
            if (buf.size() == 0) return
            if (lastMove && out.isNotEmpty() && out.last() != '\n') out.append('\n')
            val f = cur?.let { fonts[it] }
            val bytes = buf.toByteArray()
            val decoded = if (f != null) f.decode(bytes)
            else if (bytes.size >= 2 && bytes.size % 2 == 0 && bytes[0].toInt() == 0xFE && bytes[1].toInt() == 0xFF)
                String(bytes, 2, bytes.size - 2, StandardCharsets.UTF_16BE)
            else String(bytes, StandardCharsets.UTF_8)
            out.append(decoded)
            block?.text?.append(decoded)
            buf.reset()
            lastMove = false
        }
        var i = 0
        val n = content.size
        while (i < n) {
            val c = content[i].toInt().toChar()
            when (c) {
                '(' -> {
                    val (bytes, ni) = readLiteral(content, i)
                    buf.write(bytes); i = ni; lastMove = false
                }
                '<' -> {
                    if (i + 1 < n && content[i + 1] == '<'.code.toByte()) { i += 2; continue }
                    val (bytes, ni) = readHex(content, i)
                    buf.write(bytes); i = ni; lastMove = false
                }
                '/' -> {
                    val s = i + 1
                    var e = s
                    while (e < n && !isDelim(content[e])) e++
                    lastName = String(content, s, e - s, StandardCharsets.ISO_8859_1)
                    i = e
                }
                in '0'..'9', '-', '.' -> {
                    val s = i
                    var e = i + 1
                    while (e < n) {
                        val d = content[e].toInt().toChar()
                        if (d.isDigit() || d == '.' || d == '-' || d == '+') e++ else break
                    }
                    String(content, s, e - s, StandardCharsets.ISO_8859_1).toFloatOrNull()?.let { addNum(it) }
                    i = e
                }
                'B' -> {
                    if (i + 1 < n && content[i + 1] == 'T'.code.toByte()) { block = Block(curX, curY); i += 2 } else i++
                }
                'E' -> {
                    if (i + 1 < n && content[i + 1] == 'T'.code.toByte()) {
                        block?.let { if (it.text.isNotBlank()) blocks.add(it) }
                        block = null
                        i += 2
                    } else i++
                }
                'T' -> {
                    val op = if (i + 1 < n) String(content, i, 2, StandardCharsets.ISO_8859_1) else ""
                    when (op) {
                        "Tf" -> { lastName?.let { cur = it }; i += 2 }
                        "Tm" -> {
                            if (nums.size >= 2) { curX = nums[nums.size - 2]; curY = nums[nums.size - 1] }
                            place(); lastMove = true; i += 2
                        }
                        "Td", "TD" -> {
                            if (nums.size >= 2) {
                                curX += nums[nums.size - 2]
                                curY += nums[nums.size - 1]
                                if (op == "TD") leading = -nums[nums.size - 1]
                            }
                            place(); lastMove = true; i += 2
                        }
                        "T*" -> {
                            curY -= if (leading != 0f) leading else 12f
                            place(); lastMove = true; i += 2
                        }
                        "TJ", "Tj" -> { flush(); i += 2 }
                        else -> i++
                    }
                }
                else -> i++
            }
        }
        flush()
        block?.let { if (it.text.isNotBlank()) blocks.add(it) }
        return Pair(out.toString(), blocks)
    }

    // Rebuild a page from positioned blocks: top-to-bottom lines, right-to-left
    // runs inside each line (mirrors assemble_blocks in src/pdfread.rs).
    private fun assembleBlocks(blocks: List<Block>, flip: Boolean): String {
        if (blocks.isEmpty()) return ""
        val order = blocks.indices.sortedByDescending { blocks[it].y }
        val lines = ArrayList<ArrayList<Int>>()
        var lineY = Float.NaN
        for (idx in order) {
            val y = blocks[idx].y
            if (lines.isEmpty() || kotlin.math.abs(lineY - y) > 5.0f) {
                lines.add(arrayListOf(idx))
                lineY = y
            } else {
                lines[lines.size - 1].add(idx)
            }
        }
        val page = StringBuilder()
        for (line in lines) {
            val ids = line.filter { blocks[it].x >= -50f && blocks[it].x <= 3000f }.toMutableList()
            if (flip) ids.sortByDescending { blocks[it].x } else ids.sortBy { blocks[it].x }
            val steps = ArrayList<Float>()
            for (k in 0 until ids.size - 1) {
                val d = kotlin.math.abs(blocks[ids[k]].x - blocks[ids[k + 1]].x)
                if (d > 0f && d < 200f) steps.add(d)
            }
            steps.sort()
            val typical = if (steps.isEmpty()) 0f else steps[steps.size / 2]
            val text = StringBuilder()
            var prevX: Float? = null
            for (id in ids) {
                val b = blocks[id]
                val raw = b.text.toString()
                if (raw.isBlank()) continue
                if (flip) {
                    val px = prevX
                    if (px != null) {
                        val gap = kotlin.math.abs(px - b.x)
                        if (typical > 0.5f && gap > typical * 1.95f && (text.isEmpty() || text.last() != ' ')) text.append(' ')
                    }
                    prevX = b.x
                }
                text.append((if (flip) flipLine(raw) else raw).trim())
            }
            if (text.isNotBlank()) {
                if (page.isNotEmpty()) page.append('\n')
                page.append(text.trim())
            }
        }
        return page.toString()
    }

    private fun readLiteral(c: ByteArray, start: Int): Pair<ByteArray, Int> {
        var i = start + 1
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
                    'f' -> raw.write(12)
                    in '0'..'7' -> {
                        var v = 0
                        var k = 0
                        while (k < 3 && i + 1 + k < c.size && c[i + 1 + k].toInt().toChar() in '0'..'7') {
                            v = v * 8 + (c[i + 1 + k].toInt().toChar() - '0')
                            k++
                        }
                        i += k
                        raw.write(v and 0xff)
                        continue
                    }
                    else -> raw.write(n.code)
                }
                i += 2
            } else if (ch == '(') { depth++; raw.write('('.code); i++ }
            else if (ch == ')') { depth--; i++; if (depth == 0) break; raw.write(')'.code) }
            else { raw.write(c[i].toInt() and 0xff); i++ }
        }
        return raw.toByteArray() to i
    }

    private fun readHex(c: ByteArray, start: Int): Pair<ByteArray, Int> {
        var i = start + 1
        val nib = StringBuilder()
        while (i < c.size && c[i] != '>'.code.toByte()) {
            val ch = c[i].toInt().toChar()
            if (ch.isDigit() || ch in 'a'..'f' || ch in 'A'..'F') nib.append(ch)
            i++
        }
        if (i < c.size) i++
        val raw = ByteArrayOutputStream()
        var k = 0
        while (k + 1 < nib.length) { raw.write(nib.substring(k, k + 2).toInt(16)); k += 2 }
        return raw.toByteArray() to i
    }

    private fun collectPages(objs: Map<Int, Obj>, node: Int, out: MutableList<Int>, depth: Int) {
        if (depth > 64) return
        val o = objs[node] ?: return
        if (o.isType("Page")) { out.add(node); return }
        val kids = trim(o.get("Kids")) ?: return
        val s = String(kids, StandardCharsets.ISO_8859_1)
        for (mt in Regex("(\\d+)\\s+\\d+\\s+R").findAll(s)) {
            mt.groupValues[1].toIntOrNull()?.let { collectPages(objs, it, out, depth + 1) }
        }
    }

    fun extract(bytes: ByteArray): String {
        val head = String(bytes, 0, minOf(4, bytes.size), StandardCharsets.ISO_8859_1)
        if (head != "%PDF") throw IllegalArgumentException("pdf: not a PDF file")
        val objs = parseObjects(bytes)
        val pages = ArrayList<Int>()
        val cat = objs.values.firstOrNull { it.isType("Catalog") }
        cat?.refTo("Pages")?.let { collectPages(objs, it, pages, 0) }
        if (pages.isEmpty()) { for ((n, o) in objs) if (o.isType("Page")) pages.add(n) }
        if (pages.isEmpty()) {
            val out = StringBuilder()
            for (o in objs.values) {
                val data = o.stream ?: continue
                val dec = try { decodeStream(o, data) } catch (_: Exception) { data }
                if (findSeq(dec, ascii("BT"), 0) < 0) continue
                val t = pageText(dec, emptyMap()).trim()
                if (t.isNotEmpty()) { if (out.isNotEmpty()) out.append("\n\n"); out.append(t) }
            }
            if (out.isBlank()) throw IllegalArgumentException("pdf: no extractable text (scanned or image-only)")
            return fixRtl(out.toString())
        }
        val out = StringBuilder()
        val pagesBlocks = ArrayList<ArrayList<Block>>()
        for (pn in pages) {
            val page = objs[pn] ?: continue
            var resObj: Obj? = page.refTo("Resources")?.let { objs[it] }
            if (resObj == null) {
                val rv = trim(page.get("Resources"))
                if (rv != null && rv.size >= 2 && rv[0] == '<'.code.toByte()) resObj = Obj(parseDict(rv.copyOfRange(2, rv.size - 2)), null)
            }
            if (resObj == null) {
                var parent = page.refTo("Parent")
                for (d in 0 until 16) {
                    val p = parent?.let { objs[it] } ?: break
                    val r = p.refTo("Resources")
                    if (r != null) { resObj = objs[r]; break }
                    parent = p.refTo("Parent")
                }
            }
            val fonts = resObj?.let { pageFonts(objs, it) } ?: emptyMap()
            val contents = ArrayList<Int>()
            val cv = trim(page.get("Contents"))
            if (cv != null) {
                val s = String(cv, StandardCharsets.ISO_8859_1)
                for (mt in Regex("(\\d+)\\s+\\d+\\s+R").findAll(s)) mt.groupValues[1].toIntOrNull()?.let { contents.add(it) }
            }
            val pageOut = StringBuilder()
            val pageBlocks = ArrayList<Block>()
            for (cn in contents) {
                val co = objs[cn] ?: continue
                val data = co.stream ?: continue
                val dec = try { decodeStream(co, data) } catch (_: Exception) { data }
                val (t0, blocks) = pageCollect(dec, fonts)
                pageBlocks.addAll(blocks)
                val t = t0.trim()
                if (t.isNotEmpty()) {
                    if (pageOut.isNotEmpty() && pageOut.last() != '\n') pageOut.append('\n')
                    pageOut.append(t)
                }
            }
            pagesBlocks.add(pageBlocks)
            if (pageOut.isNotBlank()) {
                if (out.isNotEmpty()) out.append("\n\n")
                out.append(pageOut.toString().trim())
            }
        }
        if (out.isBlank()) throw IllegalArgumentException("pdf: no extractable text (scanned or image-only)")
        val normalized = normalizeArabic(out.toString())
        if (rtlScore(normalized) >= -10) return normalized
        // Visual-order RTL document: rebuild every page from positioned blocks.
        val rebuilt = StringBuilder()
        for (blocks in pagesBlocks) {
            val t = assembleBlocks(blocks, true).trim()
            if (t.isNotEmpty()) {
                if (rebuilt.isNotEmpty()) rebuilt.append("\n\n")
                rebuilt.append(t)
            }
        }
        if (rebuilt.isBlank()) return normalizeArabic(out.toString().split("\n").joinToString("\n") { flipLine(it) })
        return normalizeArabic(rebuilt.toString())
    }

    private fun normalizeArabic(s: String): String =
        java.text.Normalizer.normalize(s, java.text.Normalizer.Form.NFKC)

    private fun isRtlChar(c: Char): Boolean {
        val u = c.code
        if (u in 0x0660..0x0669 || u in 0x06F0..0x06F9) return false
        return u in 0x0590..0x05FF || u in 0x0600..0x06FF || u in 0x0700..0x08FF ||
            u in 0xFB50..0xFDFF || u in 0xFE70..0xFEFF
    }

    private fun countOcc(hay: String, needle: String): Int {
        if (needle.isEmpty()) return 0
        var n = 0
        var i = 0
        while (true) {
            val k = hay.indexOf(needle, i)
            if (k < 0) break
            n++
            i = k + needle.length
        }
        return n
    }

    // +1 for a common Persian bigram, -1 for its mirror image
    private fun rtlScore(t: String): Int {
        val common = arrayOf("ان", "را", "به", "در", "می", "ها", "از", "با", "که", "تا", "بر", "ین", "ست", "گر", "ار", "ون", "ود", "ده", "دا")
        var sc = 0
        for (bg in common) {
            sc += countOcc(t, bg) - countOcc(t, bg.reversed())
        }
        return sc
    }

    // visual-order line -> logical order: reverse run order, reverse RTL runs
    private fun flipLine(line: String): String {
        if (line.none { isRtlChar(it) }) return line
        val kinds = ArrayList<Int>()
        val runs = ArrayList<StringBuilder>()
        for (ch in line) {
            val k = if (ch.isWhitespace()) 2 else if (isRtlChar(ch) || !ch.isLetterOrDigit()) 0 else 1
            if (kinds.isNotEmpty() && kinds[kinds.size - 1] == k) {
                runs[runs.size - 1].append(ch)
            } else {
                kinds.add(k)
                runs.add(StringBuilder().append(ch))
            }
        }
        val sb = StringBuilder()
        for (j in runs.indices.reversed()) {
            if (kinds[j] == 0) sb.append(runs[j].toString().reversed()) else sb.append(runs[j])
        }
        return sb.toString()
    }

    // PDF writers that skip bidi store RTL lines in visual order; reading them
    // back in a bidi-aware TextView shows mirrored text. Flip when the document
    // as a whole scores as reversed.
    private fun fixRtl(text: String): String {
        val norm = normalizeArabic(text)
        if (rtlScore(norm) >= -10) return norm
        val flipped = text.split("\n").joinToString("\n") { flipLine(it) }
        return normalizeArabic(flipped)
    }
}
