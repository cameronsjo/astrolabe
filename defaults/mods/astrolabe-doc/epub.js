// FORK(astrolabe-doc): pure helpers and hardened Python 3 stdlib extractor for the native
// EPUB reader and local PDF browser handoff (CAM-3443). Pure: no imports, tested directly in bun.

export const EPUB = /\.epub$/i;
export const PDF = /\.pdf$/i;
export const EPUB_SCHEME = "epub-chapter:";
export const EPUB_CACHE_CAP = 16;
export const EPUB_MAX_ARCHIVE_BYTES = 100 * 1024 * 1024;
export const EPUB_MAX_MEMBER_BYTES = 4 * 1024 * 1024;
export const EPUB_MAX_TOTAL_BYTES = 32 * 1024 * 1024;

// Strips terminal control bytes, DEL, C1, invisible marks, bidi overrides, and Unicode tag chars.
const UNSAFE_RE = /[\u0000-\u0008\u000b-\u001f\u007f-\u009f\u00ad\u061c\u180e\u200b-\u200f\u2028-\u202e\u2060-\u2069\u3164\ufeff\u{e0000}-\u{e007f}]/gu;
const URL_CTRL_RE = /[\u0000-\u001f\u007f]/;

export const stripUnsafe = (text) => String(text ?? "").replace(UNSAFE_RE, "");

export const cleanMetaLine = (text) => stripUnsafe(text).replace(/[\r\n\t]+/g, " ").replace(/\s{2,}/g, " ").trim();

export function isEpub(path) {
  return typeof path === "string" && EPUB.test(path.replace(/[?#].*$/, ""));
}

export function isPdf(path) {
  return typeof path === "string" && PDF.test(path.replace(/[?#].*$/, ""));
}

// Encodes an absolute POSIX path as an RFC 8089 file:/// URL, percent-encoding spaces, `#`, `?`,
// `%`, non-ASCII, and reserved characters while preserving `/` separators. Rejects relative paths,
// `..` segments, and control bytes.
export function encodeFileUrl(absPath) {
  if (typeof absPath !== "string" || !absPath.startsWith("/") || URL_CTRL_RE.test(absPath)) return null;
  const parts = absPath.split("/");
  if (parts.includes("..")) return null;
  try {
    const encoded = parts.map((seg) => encodeURIComponent(seg).replace(/[!'()*]/g, (c) => "%" + c.charCodeAt(0).toString(16).toUpperCase()));
    return "file://" + encoded.join("/");
  } catch {
    return null;
  }
}

// Parses an internal `epub-chapter:<index>#<anchor>` URL. Returns `{ index, anchor }` or null.
export function epubChapterTarget(url) {
  if (typeof url !== "string" || !url.startsWith(EPUB_SCHEME)) return null;
  const rest = url.slice(EPUB_SCHEME.length);
  const hash = rest.indexOf("#");
  const idxPart = hash >= 0 ? rest.slice(0, hash) : rest;
  if (!/^\d+$/.test(idxPart)) return null;
  const index = Number(idxPart);
  if (!Number.isSafeInteger(index) || index < 0) return null;
  let anchor = null;
  if (hash >= 0) {
    const rawAnchor = rest.slice(hash + 1);
    if (rawAnchor) {
      try { anchor = decodeURIComponent(rawAnchor); } catch { anchor = rawAnchor; }
      anchor = cleanMetaLine(anchor) || null;
    }
  }
  return { index, anchor };
}

// Validates and sanitizes EPUB metadata returned by `EPUB_PY` `meta` mode.
export function parseEpubMeta(raw) {
  let obj = raw;
  if (typeof raw === "string") {
    try { obj = JSON.parse(raw); } catch { return null; }
  }
  if (!obj || typeof obj !== "object" || Array.isArray(obj) || !Array.isArray(obj.chapters)) return null;
  const chapters = [];
  for (let i = 0; i < obj.chapters.length; i++) {
    const c = obj.chapters[i];
    if (!c || typeof c !== "object") continue;
    const index = Number.isInteger(c.index) && c.index >= 0 ? c.index : i;
    const href = typeof c.href === "string" ? cleanMetaLine(c.href) : "";
    const id = typeof c.id === "string" ? cleanMetaLine(c.id) : "";
    const title = cleanMetaLine(c.title) || `Chapter ${index + 1}`;
    chapters.push({ index, title, href, id });
  }
  return {
    title: cleanMetaLine(obj.title) || "Untitled book",
    creator: cleanMetaLine(obj.creator),
    chapters,
  };
}

// Formats the path label passed to `commentMessage` for highlighted EPUB passages:
// `<path> (Chapter N — <Title>)` -> `"Comment on <path> (Chapter N — <Title>):"`.
export function epubCommentPrefix(path, chapterIndex, chapterTitle) {
  const n = Number.isInteger(chapterIndex) && chapterIndex >= 0 ? chapterIndex + 1 : 1;
  const cleanPath = cleanMetaLine(path);
  const title = cleanMetaLine(chapterTitle);
  return title ? `${cleanPath} (Chapter ${n} — ${title})` : `${cleanPath} (Chapter ${n})`;
}

// Small bounded LRU cache for extracted chapters (default cap: 16).
export function createChapterCache(cap = EPUB_CACHE_CAP) {
  const max = Number.isInteger(cap) && cap > 0 ? cap : EPUB_CACHE_CAP;
  const map = new Map();
  return {
    get(key) {
      if (!map.has(key)) return undefined;
      const val = map.get(key);
      map.delete(key);
      map.set(key, val);
      return val;
    },
    set(key, value) {
      if (map.has(key)) map.delete(key);
      map.set(key, value);
      while (map.size > max) {
        const oldest = map.keys().next().value;
        map.delete(oldest);
      }
      return value;
    },
    has(key) {
      return map.has(key);
    },
    delete(key) {
      return map.delete(key);
    },
    clear() {
      map.clear();
    },
    keys() {
      return [...map.keys()];
    },
    get size() {
      return map.size;
    },
  };
}

// Strips blank lines, full-line comments, and shrinks 4-space indents to 1-space so the
// inline `-c` script stays well under Windows' 32,767-char CreateProcessW command-line cap.
const compactPy = (src) => src
  .split("\n")
  .map((line) => line.replace(/[ \t]+$/, ""))
  .filter((line) => {
    const trimmed = line.trimStart();
    return trimmed !== "" && !trimmed.startsWith("#");
  })
  .map((line) => {
    const lead = line.length - line.trimStart().length;
    return " ".repeat(Math.floor(lead / 4) + (lead % 4)) + line.trimStart();
  })
  .join("\n");

// Hardened Python 3 stdlib EPUB extractor invoked with `python3 -I -c EPUB_PY <path> meta`
// or `python3 -I -c EPUB_PY <path> chapter <index>`.
export const EPUB_PY = compactPy(String.raw`
import html
import json
import os
import posixpath
import re
import stat
import sys
import urllib.parse
import xml.etree.ElementTree as ET
import zipfile
from html.parser import HTMLParser

MAX_ARCHIVE_BYTES = 100 * 1024 * 1024
MAX_MEMBER_BYTES = 4 * 1024 * 1024
MAX_TOTAL_BYTES = 32 * 1024 * 1024
CHUNK_SIZE = 65536
XML_EXTS = (".xml", ".opf", ".ncx", ".xhtml", ".html", ".htm", ".nav")

INVISIBLE_RE = re.compile(
    r"[\u00ad\u061c\u180e\u200b-\u200f\u2028-\u202e\u2060-\u2069\u3164\ufeff\U000e0000-\U000e007f]"
)
UNSAFE_RE = re.compile(
    r"[\u0000-\u0008\u000b-\u001f\u007f-\u009f\u00ad\u061c\u180e"
    r"\u200b-\u200f\u2028-\u202e\u2060-\u2069\u3164\ufeff\U000e0000-\U000e007f]"
)
URL_ENCODE_RE = re.compile(r"[\x00-\x1f\x7f-\x9f\s<>()]")
ENTITY_RE = re.compile(r"<!\s*ENTITY\b", re.IGNORECASE)
RAW_ENTITY_RE = re.compile(rb"<!\s*ENTITY\b", re.IGNORECASE)
LANG_RE = re.compile(r"(?:^|\s)(?:language|lang)-([A-Za-z0-9_+-]+)")

total_scanned = 0


def fail(msg):
    sys.stderr.write(clean_line(msg) + "\n")
    sys.exit(1)


def clean_text(s):
    if s is None:
        return ""
    return UNSAFE_RE.sub("", str(s))


def clean_line(s):
    if s is None:
        return ""
    out = clean_text(s)
    out = re.sub(r"[\r\n\t]+", " ", out)
    out = re.sub(r"\s{2,}", " ", out)
    return out.strip()


def encode_url_char(match):
    return "".join(f"%{b:02X}" for b in match.group(0).encode("utf-8"))


def local_tag(tag):
    if not isinstance(tag, str):
        return ""
    if "}" in tag:
        return tag.rsplit("}", 1)[1].lower()
    if ":" in tag:
        return tag.rsplit(":", 1)[1].lower()
    return tag.lower()


def check_member_name(name):
    if not name or not isinstance(name, str):
        fail("Invalid empty zip member name")
    for ch in name:
        code = ord(ch)
        if code < 0x20 or code == 0x7F:
            fail("Zip member name contains control character")
    if name.startswith("/") or name.startswith("\\"):
        fail("Zip member name must not be absolute")
    if len(name) >= 2 and name[1] == ":":
        fail("Zip member name must not contain drive prefix")
    parts = re.split(r"[/\\]", name)
    if ".." in parts:
        fail("Zip member name contains parent traversal '..'")


def decode_xml_bytes(raw):
    if raw.startswith(b"\xff\xfe\x00\x00") or raw.startswith(b"\x00\x00\xfe\xff"):
        return raw.decode("utf-32", errors="replace")
    if raw.startswith(b"\xff\xfe") or raw.startswith(b"\xfe\xff"):
        return raw.decode("utf-16", errors="replace")
    if raw.startswith(b"\xef\xbb\xbf"):
        return raw[3:].decode("utf-8", errors="replace")
    return raw.decode("utf-8", errors="replace")


def check_xxe(raw, text):
    if RAW_ENTITY_RE.search(raw) or ENTITY_RE.search(text):
        fail("Rejected XML containing forbidden <!ENTITY declaration")


def norm_zip_path(base_dir, href):
    raw_href = urllib.parse.unquote(href.split("#", 1)[0].split("?", 1)[0]).strip()
    if not raw_href:
        return ""
    if raw_href.startswith("/") or raw_href.startswith("\\") or "\\" in raw_href:
        raise ValueError("EPUB internal path must not be absolute or contain backslashes")
    if len(raw_href) >= 2 and raw_href[1] == ":":
        raise ValueError("EPUB internal path must not contain drive prefix")
    joined = posixpath.normpath(posixpath.join(base_dir, raw_href) if base_dir else raw_href)
    if joined == ".." or joined.startswith("../") or "/../" in joined or joined.startswith("/"):
        raise ValueError("EPUB internal path escapes archive root")
    return joined


def split_href(href):
    if "#" in href:
        p, a = href.split("#", 1)
        return p, urllib.parse.unquote(a).strip()
    return href, ""


def open_epub(path):
    try:
        lst = os.lstat(path)
    except OSError as exc:
        fail(f"Cannot stat EPUB: {exc}")
    if stat.S_ISLNK(lst.st_mode):
        fail("Refusing to open symlink EPUB")
    if not stat.S_ISREG(lst.st_mode):
        fail("EPUB path is not a regular file")
    if lst.st_size > MAX_ARCHIVE_BYTES:
        fail("EPUB archive exceeds 100 MB limit")
    flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_BINARY", 0)
    try:
        fd = os.open(path, flags)
    except OSError as exc:
        fail(f"Cannot open EPUB safely: {exc}")
    try:
        fst = os.fstat(fd)
        if not stat.S_ISREG(fst.st_mode):
            os.close(fd)
            fail("EPUB descriptor is not a regular file")
        if fst.st_size > MAX_ARCHIVE_BYTES:
            os.close(fd)
            fail("EPUB archive exceeds 100 MB limit")
        fh = os.fdopen(fd, "rb")
    except Exception:
        try:
            os.close(fd)
        except OSError:
            pass
        raise
    try:
        zf = zipfile.ZipFile(fh, "r")
    except zipfile.BadZipFile as exc:
        fh.close()
        fail(f"Invalid EPUB archive: {exc}")
    xml_declared = 0
    for info in zf.infolist():
        check_member_name(info.filename)
        lower = info.filename.lower()
        if lower.endswith(XML_EXTS):
            if info.file_size > MAX_MEMBER_BYTES:
                zf.close()
                fh.close()
                fail(f"Zip member exceeds 4 MB uncompressed limit: {info.filename}")
            xml_declared += max(0, info.file_size)
            if xml_declared > MAX_TOTAL_BYTES:
                zf.close()
                fh.close()
                fail("EPUB uncompressed content exceeds 32 MB safety limit")
    return zf, fh


def build_member_index(zf):
    exact = {}
    lower = {}
    for info in zf.infolist():
        name = posixpath.normpath(info.filename) if info.filename else info.filename
        exact[info.filename] = info
        exact[name] = info
        lower[info.filename.lower()] = info
        lower[name.lower()] = info
    return exact, lower


def find_info(index, path):
    exact, lower = index
    return exact.get(path) or lower.get(path.lower())


def read_member(zf, index, path, xml_guard=True):
    global total_scanned
    info = find_info(index, path)
    if info is None:
        return None, None
    if info.file_size > MAX_MEMBER_BYTES:
        fail(f"Zip member exceeds 4 MB uncompressed limit: {info.filename}")
    chunks = []
    member_bytes = 0
    try:
        with zf.open(info, "r") as fp:
            while True:
                chunk = fp.read(CHUNK_SIZE)
                if not chunk:
                    break
                member_bytes += len(chunk)
                total_scanned += len(chunk)
                if member_bytes > MAX_MEMBER_BYTES:
                    fail(f"Zip member exceeds 4 MB uncompressed limit: {info.filename}")
                if total_scanned > MAX_TOTAL_BYTES:
                    fail("EPUB total uncompressed bytes scanned exceeds 32 MB limit")
                chunks.append(chunk)
    except zipfile.BadZipFile as exc:
        fail(f"Corrupt zip member {info.filename}: {exc}")
    raw = b"".join(chunks)
    text = decode_xml_bytes(raw)
    if xml_guard:
        check_xxe(raw, text)
    return raw, text


def parse_xml(raw, text, label):
    check_xxe(raw, text)
    # Strip leading XML encoding declaration if we already decoded from UTF-16/32 so ET parses Unicode str.
    safe_text = re.sub(r"^\s*<\?xml[^>]*encoding\s*=\s*['\"][^'\"]+['\"][^>]*\?>", "", text, count=1, flags=re.IGNORECASE)
    try:
        return ET.fromstring(safe_text)
    except ET.ParseError as exc:
        fail(f"Invalid XML in {label}: {exc}")


class NavTocParser(HTMLParser):
    def __init__(self, base_dir):
        super().__init__(convert_charrefs=True)
        self.base_dir = base_dir
        self.nav_depth = 0
        self.toc_nav_depth = 0
        self.in_a = False
        self.cur_href = ""
        self.cur_text = []
        self.toc_entries = []
        self.fallback_entries = []

    def handle_starttag(self, tag, attrs):
        t = tag.lower()
        ad = {k.lower(): (v or "") for k, v in attrs}
        if t == "nav":
            self.nav_depth += 1
            etype = ad.get("epub:type", "") or ad.get("type", "")
            role = ad.get("role", "")
            if self.toc_nav_depth == 0 and (
                "toc" in etype.lower().split() or role.lower() == "doc-toc"
            ):
                self.toc_nav_depth = self.nav_depth
        elif t == "a" and self.nav_depth > 0:
            href = ad.get("href", "").strip()
            if href:
                self.in_a = True
                self.cur_href = href
                self.cur_text = []

    def handle_endtag(self, tag):
        t = tag.lower()
        if t == "a" and self.in_a:
            label = clean_line("".join(self.cur_text))
            if label and self.cur_href:
                raw_path, _ = split_href(self.cur_href)
                if raw_path:
                    try:
                        norm = norm_zip_path(self.base_dir, raw_path)
                        if norm:
                            if self.toc_nav_depth > 0:
                                self.toc_entries.append((norm, label))
                            else:
                                self.fallback_entries.append((norm, label))
                    except ValueError:
                        pass
            self.in_a = False
            self.cur_href = ""
            self.cur_text = []
        elif t == "nav" and self.nav_depth > 0:
            if self.nav_depth == self.toc_nav_depth:
                self.toc_nav_depth = 0
            self.nav_depth -= 1

    def handle_data(self, data):
        if self.in_a:
            self.cur_text.append(data)


def parse_epub3_nav(text, nav_path):
    base_dir = posixpath.dirname(nav_path)
    parser = NavTocParser(base_dir)
    parser.feed(text)
    parser.close()
    entries = parser.toc_entries or parser.fallback_entries
    toc = {}
    for norm, label in entries:
        toc.setdefault(norm.lower(), label)
    return toc


def parse_ncx(raw, text, ncx_path):
    base_dir = posixpath.dirname(ncx_path)
    root = parse_xml(raw, text, ncx_path)
    toc = {}

    def walk(el):
        for child in el:
            if local_tag(child.tag) == "navpoint":
                label = ""
                src = ""
                for sub in child:
                    st = local_tag(sub.tag)
                    if st == "navlabel":
                        for tnode in sub.iter():
                            if local_tag(tnode.tag) == "text" and tnode.text:
                                label = clean_line("".join(tnode.itertext()))
                                break
                    elif st == "content":
                        src = sub.attrib.get("src", "").strip()
                if label and src:
                    raw_path, _ = split_href(src)
                    if raw_path:
                        try:
                            norm = norm_zip_path(base_dir, raw_path)
                            if norm:
                                toc.setdefault(norm.lower(), label)
                        except ValueError:
                            pass
                walk(child)
            else:
                walk(child)

    walk(root)
    return toc


def filename_title(href):
    stem = posixpath.splitext(posixpath.basename(href))[0]
    stem = re.sub(r"[_-]+", " ", stem).strip()
    return clean_line(stem) or "Chapter"


class MarkdownConverter(HTMLParser):
    SKIP_TAGS = {"script", "style", "svg", "iframe", "object", "embed", "noscript", "template", "math"}
    HEADING_TAGS = {"h1": 1, "h2": 2, "h3": 3, "h4": 4, "h5": 5, "h6": 6}
    BLOCK_TAGS = {"p", "div", "section", "article", "header", "footer", "main", "aside", "figure", "figcaption", "address", "dt", "dd"}

    def __init__(self, chapter_dir, current_index, href_to_index):
        super().__init__(convert_charrefs=True)
        self.chapter_dir = chapter_dir
        self.current_index = current_index
        self.href_to_index = href_to_index
        self.skip_stack = []
        self.in_head = False
        self.in_title = False
        self.html_title = []
        self.first_heading = ""
        self.anchors = []
        self.seen_anchors = set()

        self.out = []
        self.in_pre = False
        self.pre_lang = ""
        self.pre_buf = []
        self.in_code = False
        self.code_buf = []
        self.blockquote_depth = 0
        self.bq_need_prefix = False
        self.list_stack = []  # [{"type": "ul"|"ol", "count": 0}]
        self.in_heading = 0
        self.heading_buf = []
        self.link_stack = []  # [{"href": resolved_or_none, "buf": []}]
        self.in_table = False
        self.table_rows = []
        self.table_header_rows = 0
        self.in_thead = False
        self.in_row = False
        self.cur_row = []
        self.in_cell = False
        self.cur_cell = []
        self.in_li = False
        self.li_buf = []
        self.pending_para = False

    def _append_out(self, s):
        if not s:
            return
        if self.blockquote_depth > 0 and self.bq_need_prefix and s.strip():
            prefix = "> " * self.blockquote_depth
            self.out.append(prefix + s.lstrip(" "))
            self.bq_need_prefix = False
        else:
            self.out.append(s)

    def _emit_raw(self, s):
        if not s:
            return
        if self.in_cell:
            self.cur_cell.append(s)
        elif self.in_heading:
            self.heading_buf.append(s)
        elif self.link_stack:
            self.link_stack[-1]["buf"].append(s)
        elif self.in_li and not self.in_pre:
            self.li_buf.append(s)
        else:
            self._append_out(s)

    def _record_anchor(self, el_id, text="", level=0):
        aid = clean_line(el_id)
        if not aid or aid in self.seen_anchors:
            return
        self.seen_anchors.add(aid)
        entry = {"id": aid}
        if text:
            entry["text"] = clean_line(text)[:120]
        if level:
            entry["level"] = level
        self.anchors.append(entry)

    def _resolve_link(self, href):
        raw = (href or "").strip()
        if not raw:
            return None
        if raw.startswith("#"):
            frag = clean_text(urllib.parse.unquote(raw[1:])).strip()
            if not frag:
                return None
            return f"epub-chapter:{self.current_index}#{urllib.parse.quote(frag, safe='A-Za-z0-9._:-')}"
        lower = raw.lower()
        if lower.startswith("http://") or lower.startswith("https://"):
            cleaned_url = INVISIBLE_RE.sub("", raw)
            return URL_ENCODE_RE.sub(encode_url_char, cleaned_url)
        if re.match(r"^[a-z][a-z0-9+.-]*:", lower):
            return None
        path_part, frag = split_href(raw)
        try:
            target_path = norm_zip_path(self.chapter_dir, path_part)
        except ValueError:
            return None
        if target_path and target_path.lower() in self.href_to_index:
            t_idx = self.href_to_index[target_path.lower()]
            if frag:
                safe_frag = clean_text(frag).strip()
                if safe_frag:
                    return f"epub-chapter:{t_idx}#{urllib.parse.quote(safe_frag, safe='A-Za-z0-9._:-')}"
            return f"epub-chapter:{t_idx}"
        return None

    def _prefix_bq(self, text):
        if self.blockquote_depth <= 0:
            return text
        prefix = "> " * self.blockquote_depth
        lines = text.split("\n")
        return "\n".join(prefix + ln if ln.strip() else prefix.rstrip() for ln in lines)

    def _flush_block_break(self):
        if self.in_cell or self.in_heading or self.in_pre or self.in_li:
            return
        if self.out and not self.out[-1].endswith("\n\n"):
            self.out.append("\n\n")
        if self.blockquote_depth > 0:
            self.bq_need_prefix = True

    def _flush_li(self):
        if not self.in_li:
            return
        content = clean_text("".join(self.li_buf)).strip()
        content = re.sub(r"\n{2,}", "\n", content)
        self.li_buf = []
        self.in_li = False
        if not self.list_stack:
            return
        depth = max(0, len(self.list_stack) - 1)
        frame = self.list_stack[-1]
        frame["count"] += 1
        marker = f"{frame['count']}. " if frame["type"] == "ol" else "- "
        indent = "  " * depth
        lines = content.split("\n") if content else [""]
        first = f"{indent}{marker}{lines[0]}"
        rest = "\n".join(f"{indent}  {ln}" if ln.strip() else "" for ln in lines[1:])
        block = first + ("\n" + rest if rest else "") + "\n"
        if self.blockquote_depth > 0:
            block = self._prefix_bq(block.rstrip("\n")) + "\n"
        self.out.append(block)

    def _flush_table(self):
        if not self.table_rows:
            return
        cols = max(len(r) for r in self.table_rows)
        if cols == 0:
            self.table_rows = []
            return
        def fmt_row(r):
            padded = r + [""] * (cols - len(r))
            return "| " + " | ".join(padded) + " |"
        lines = []
        header_idx = 0
        lines.append(fmt_row(self.table_rows[header_idx]))
        lines.append("| " + " | ".join(["---"] * cols) + " |")
        for r in self.table_rows[1:]:
            lines.append(fmt_row(r))
        self.out.append("\n\n" + "\n".join(lines) + "\n\n")
        self.table_rows = []
        self.table_header_rows = 0

    def handle_starttag(self, tag, attrs):
        t = tag.lower()
        ad = {k.lower(): (v or "") for k, v in attrs}
        if self.skip_stack:
            if t in self.SKIP_TAGS:
                self.skip_stack.append(t)
            return
        if t in self.SKIP_TAGS:
            self.skip_stack.append(t)
            return
        if t == "img":
            # Drop all external and data images so TextView never fetches from book content.
            return
        if t == "head":
            self.in_head = True
            return
        if self.in_head:
            if t == "title":
                self.in_title = True
            return

        el_id = ad.get("id") or ad.get("name") or ""
        if el_id and t not in self.HEADING_TAGS:
            self._record_anchor(el_id)

        if t == "pre":
            if self.in_li:
                self._flush_li()
            self._flush_block_break()
            self.in_pre = True
            self.pre_buf = []
            m = LANG_RE.search(ad.get("class", ""))
            self.pre_lang = m.group(1) if m else ""
            return
        if self.in_pre:
            if t == "code" and not self.pre_lang:
                m = LANG_RE.search(ad.get("class", ""))
                if m:
                    self.pre_lang = m.group(1)
            elif t == "br":
                self.pre_buf.append("\n")
            return

        if t in self.HEADING_TAGS:
            if self.in_li:
                self._flush_li()
            self._flush_block_break()
            self.in_heading = self.HEADING_TAGS[t]
            self.heading_buf = []
            self.heading_id = el_id
            return
        if t == "code":
            self.in_code = True
            self.code_buf = []
            return
        if t in ("strong", "b"):
            self._emit_raw("**")
            return
        if t in ("em", "i"):
            self._emit_raw("*")
            return
        if t in ("del", "s"):
            self._emit_raw("~~")
            return
        if t == "a":
            resolved = self._resolve_link(ad.get("href", ""))
            self.link_stack.append({"href": resolved, "buf": []})
            return
        if t == "br":
            self._emit_raw(" " if self.in_cell else "\n")
            return
        if t == "hr":
            self._flush_li()
            self._flush_block_break()
            self.out.append("\n\n---\n\n")
            return
        if t == "blockquote":
            self._flush_li()
            self._flush_block_break()
            self.blockquote_depth += 1
            self.bq_need_prefix = True
            return
        if t in ("ul", "ol"):
            if self.in_li:
                self._flush_li()
            elif not self.list_stack:
                self._flush_block_break()
            self.list_stack.append({"type": t, "count": 0})
            return
        if t == "li":
            if self.in_li:
                self._flush_li()
            self.in_li = True
            self.li_buf = []
            return
        if t == "table":
            self._flush_li()
            self._flush_block_break()
            self.in_table = True
            self.table_rows = []
            return
        if t == "thead":
            self.in_thead = True
            return
        if t == "tr" and self.in_table:
            self.in_row = True
            self.cur_row = []
            return
        if t in ("th", "td") and self.in_row:
            self.in_cell = True
            self.cur_cell = []
            return
        if t in self.BLOCK_TAGS:
            if self.in_cell:
                self._emit_raw(" ")
            elif not self.in_li:
                self._flush_block_break()

    def handle_endtag(self, tag):
        t = tag.lower()
        if self.skip_stack:
            if t == self.skip_stack[-1]:
                self.skip_stack.pop()
            elif t in self.skip_stack:
                while self.skip_stack and self.skip_stack.pop() != t:
                    pass
            return
        if t == "head":
            self.in_head = False
            return
        if self.in_head:
            if t == "title":
                self.in_title = False
            return
        if t == "pre" and self.in_pre:
            body = clean_text("".join(self.pre_buf).replace("\r\n", "\n").replace("\r", "\n"))
            if body.endswith("\n"):
                body = body[:-1]
            bt = chr(96)
            runs = [len(m.group(0)) for m in re.finditer(bt + "+", body)]
            fence = bt * max(3, (max(runs) + 1 if runs else 3))
            block = f"{fence}{self.pre_lang}\n{body}\n{fence}"
            if self.blockquote_depth > 0:
                block = self._prefix_bq(block)
            self.out.append("\n\n" + block + "\n\n")
            self.in_pre = False
            self.pre_lang = ""
            self.pre_buf = []
            return
        if self.in_pre:
            return
        if t in self.HEADING_TAGS and self.in_heading:
            level = self.in_heading
            txt = clean_line("".join(self.heading_buf))
            self.in_heading = 0
            self.heading_buf = []
            hid = getattr(self, "heading_id", "")
            self.heading_id = ""
            if txt:
                if not self.first_heading and level <= 3:
                    self.first_heading = txt
                if hid:
                    self._record_anchor(hid, txt, level)
                line = ("#" * level) + " " + txt
                if self.blockquote_depth > 0:
                    line = self._prefix_bq(line)
                self.out.append("\n\n" + line + "\n\n")
            return
        if t == "code" and self.in_code:
            code_txt = clean_text("".join(self.code_buf).replace("\r\n", "\n").replace("\r", "\n").replace("\n", " "))
            self.in_code = False
            self.code_buf = []
            bt = chr(96)
            runs = [len(m.group(0)) for m in re.finditer(bt + "+", code_txt)]
            delim = bt * ((max(runs) + 1) if runs else 1)
            pad = " " if (code_txt.startswith(bt) or code_txt.endswith(bt)) else ""
            self._emit_raw(f"{delim}{pad}{code_txt}{pad}{delim}")
            return
        if t in ("strong", "b"):
            self._emit_raw("**")
            return
        if t in ("em", "i"):
            self._emit_raw("*")
            return
        if t in ("del", "s"):
            self._emit_raw("~~")
            return
        if t == "a" and self.link_stack:
            item = self.link_stack.pop()
            label = clean_text("".join(item["buf"])).strip()
            href = item["href"]
            if href and label:
                safe_label = re.sub(r"\\+(?=[\[\]]|$)", lambda m: m.group(0) * 2, label)
                safe_label = safe_label.replace("[", r"\[").replace("]", r"\]")
                self._emit_raw(f"[{safe_label}]({href})")
            elif label:
                self._emit_raw(label)
            return
        if t == "li":
            self._flush_li()
            return
        if t in ("ul", "ol") and self.list_stack:
            if self.in_li:
                self._flush_li()
            self.list_stack.pop()
            if not self.list_stack:
                self.out.append("\n")
            return
        if t == "blockquote" and self.blockquote_depth > 0:
            self._flush_li()
            self.blockquote_depth -= 1
            self.bq_need_prefix = self.blockquote_depth > 0
            self.out.append("\n\n")
            return
        if t in ("th", "td") and self.in_cell:
            cell = clean_line("".join(self.cur_cell)).replace("|", "\\|")
            self.cur_row.append(cell)
            self.in_cell = False
            self.cur_cell = []
            return
        if t == "tr" and self.in_row:
            if any(c for c in self.cur_row):
                self.table_rows.append(self.cur_row)
                if self.in_thead:
                    self.table_header_rows += 1
            self.in_row = False
            self.cur_row = []
            return
        if t == "thead":
            self.in_thead = False
            return
        if t == "table" and self.in_table:
            self._flush_table()
            self.in_table = False
            return
        if t in self.BLOCK_TAGS:
            if self.in_li:
                self._emit_raw("\n")
            elif self.blockquote_depth > 0 and not self.in_cell:
                self._flush_bq_para()
            elif not self.in_cell:
                self._flush_block_break()

    def _flush_bq_para(self):
        if self.out and not self.out[-1].endswith("\n\n"):
            self.out.append("\n\n")
        self.bq_need_prefix = self.blockquote_depth > 0

    def handle_data(self, data):
        if self.skip_stack:
            return
        if self.in_head:
            if self.in_title:
                self.html_title.append(clean_text(data))
            return
        if self.in_pre:
            self.pre_buf.append(clean_text(data.replace("\r\n", "\n").replace("\r", "\n")))
            return
        if self.in_code:
            self.code_buf.append(clean_text(data.replace("\r\n", "\n").replace("\r", "\n")))
            return
        cleaned = clean_text(data.replace("\r\n", "\n").replace("\r", "\n"))
        if self.in_cell or self.in_heading:
            cleaned = re.sub(r"\s+", " ", cleaned)
        else:
            cleaned = re.sub(r"[ \t\n]+", " ", cleaned)
            if cleaned == " " and (not self.out or self.out[-1].endswith("\n")) and not self.link_stack and not self.in_li:
                return
        self._emit_raw(cleaned)

    def handle_startendtag(self, tag, attrs):
        t = tag.lower()
        if t in ("br", "hr"):
            self.handle_starttag(tag, attrs)
        elif t == "img" or t in self.SKIP_TAGS:
            return
        else:
            self.handle_starttag(tag, attrs)
            self.handle_endtag(tag)

    def get_markdown(self):
        if self.in_li:
            self._flush_li()
        if self.in_table:
            self._flush_table()
        raw = clean_text("".join(self.out).replace("\r\n", "\n").replace("\r", "\n"))
        lines = [ln.rstrip() for ln in raw.split("\n")]
        # Drop stray empty blockquote markers at edges and collapse excessive blank lines.
        cleaned_lines = []
        blank_run = 0
        for ln in lines:
            if not ln.strip():
                blank_run += 1
                if blank_run <= 1:
                    cleaned_lines.append("")
            else:
                blank_run = 0
                cleaned_lines.append(ln)
        return "\n".join(cleaned_lines).strip()

    def get_fallback_title(self):
        return self.first_heading or clean_line("".join(self.html_title))


def load_book(zf, index):
    c_raw, c_text = read_member(zf, index, "META-INF/container.xml")
    if c_raw is None:
        fail("EPUB missing META-INF/container.xml")
    c_root = parse_xml(c_raw, c_text, "META-INF/container.xml")
    opf_path = ""
    for el in c_root.iter():
        if local_tag(el.tag) == "rootfile":
            opf_path = el.attrib.get("full-path", "").strip()
            if opf_path:
                break
    if not opf_path:
        fail("EPUB container.xml missing rootfile full-path")
    try:
        opf_path = norm_zip_path("", opf_path)
    except ValueError as exc:
        fail(str(exc))
    opf_raw, opf_text = read_member(zf, index, opf_path)
    if opf_raw is None:
        fail(f"EPUB missing OPF package: {opf_path}")
    opf_root = parse_xml(opf_raw, opf_text, opf_path)
    opf_dir = posixpath.dirname(opf_path)

    titles = []
    creators = []
    manifest = {}
    spine_ids = []
    spine_toc_id = ""
    nav_path = ""
    ncx_path = ""

    for el in opf_root.iter():
        t = local_tag(el.tag)
        if t == "title":
            val = clean_line("".join(el.itertext()))
            if val:
                titles.append(val)
        elif t == "creator":
            val = clean_line("".join(el.itertext()))
            if val:
                creators.append(val)
        elif t == "item":
            iid = el.attrib.get("id", "").strip()
            href = el.attrib.get("href", "").strip()
            mtype = el.attrib.get("media-type", "").strip().lower()
            props = el.attrib.get("properties", "").strip().lower().split()
            if iid and href:
                try:
                    full = norm_zip_path(opf_dir, href)
                except ValueError as exc:
                    fail(str(exc))
                manifest[iid] = {"id": iid, "href": full, "media_type": mtype, "properties": props}
                if "nav" in props and not nav_path:
                    nav_path = full
                if mtype == "application/x-dtbncx+xml" and not ncx_path:
                    ncx_path = full
        elif t == "spine":
            spine_toc_id = el.attrib.get("toc", "").strip()
        elif t == "itemref":
            idref = el.attrib.get("idref", "").strip()
            if idref:
                spine_ids.append(idref)

    if spine_toc_id and spine_toc_id in manifest:
        ncx_path = manifest[spine_toc_id]["href"]

    toc_titles = {}
    if nav_path:
        nav_raw, nav_text = read_member(zf, index, nav_path)
        if nav_raw is not None:
            toc_titles = parse_epub3_nav(nav_text, nav_path)
    if not toc_titles and ncx_path:
        ncx_raw, ncx_text = read_member(zf, index, ncx_path)
        if ncx_raw is not None:
            toc_titles = parse_ncx(ncx_raw, ncx_text, ncx_path)

    spine_items = []
    for iid in spine_ids:
        item = manifest.get(iid)
        if not item:
            continue
        mt = item["media_type"]
        lh = item["href"].lower()
        if "xhtml" in mt or "html" in mt or lh.endswith((".xhtml", ".html", ".htm")):
            spine_items.append(item)

    href_to_index = {}
    for i, item in enumerate(spine_items):
        href_to_index[item["href"].lower()] = i

    book_title = titles[0] if titles else clean_line(posixpath.splitext(posixpath.basename(opf_path))[0]) or "Untitled book"
    creator = ", ".join(dict.fromkeys(creators))
    return book_title, creator, spine_items, toc_titles, href_to_index


def extract_chapter(zf, index, spine_items, toc_titles, href_to_index, ch_index):
    if ch_index < 0 or ch_index >= len(spine_items):
        fail(f"Chapter index out of range: {ch_index}")
    item = spine_items[ch_index]
    href = item["href"]
    raw, text = read_member(zf, index, href)
    if raw is None:
        fail(f"Chapter file missing from EPUB: {href}")
    conv = MarkdownConverter(posixpath.dirname(href), ch_index, href_to_index)
    conv.feed(text)
    conv.close()
    md = conv.get_markdown()
    title = toc_titles.get(href.lower()) or conv.get_fallback_title() or filename_title(href)
    return {
        "index": ch_index,
        "title": clean_line(title),
        "href": clean_line(href),
        "markdown": md,
        "anchors": conv.anchors,
    }


def main():
    if len(sys.argv) < 3:
        fail("Usage: epub.py <path> <meta|chapter> [index]")
    path = sys.argv[1]
    mode = sys.argv[2]
    zf, fh = open_epub(path)
    try:
        index = build_member_index(zf)
        book_title, creator, spine_items, toc_titles, href_to_index = load_book(zf, index)
        if mode == "meta":
            chapters = []
            for i, item in enumerate(spine_items):
                href = item["href"]
                title = toc_titles.get(href.lower())
                if not title:
                    raw, text = read_member(zf, index, href)
                    if raw is not None:
                        conv = MarkdownConverter(posixpath.dirname(href), i, href_to_index)
                        conv.feed(text)
                        conv.close()
                        title = conv.get_fallback_title()
                if not title:
                    title = filename_title(href)
                chapters.append({
                    "index": i,
                    "title": clean_line(title),
                    "href": clean_line(href),
                    "id": clean_line(item["id"]),
                })
            print(json.dumps({"title": book_title, "creator": creator, "chapters": chapters}, ensure_ascii=False))
        elif mode == "chapter":
            if len(sys.argv) < 4 or not (sys.argv[3].isascii() and sys.argv[3].isdigit()):
                fail("Chapter mode requires a non-negative integer index")
            ch_index = int(sys.argv[3])
            print(json.dumps(extract_chapter(zf, index, spine_items, toc_titles, href_to_index, ch_index), ensure_ascii=False))
        else:
            fail(f"Unknown mode: {mode}")
    finally:
        zf.close()
        fh.close()


if __name__ == "__main__":
    main()
`);
