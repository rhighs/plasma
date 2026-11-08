use reqwest::Url;

const MAX_DEPTH: usize = 256;
const MAX_NODES: usize = 400_000;
const UNWIND: usize = 64;

const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track",
    "wbr",
];
const DROP: &[&str] = &[
    "nav", "footer", "aside", "svg", "iframe", "noscript", "template", "form", "head", "button",
    "select", "dialog",
];
const TRACKING: &[&str] = &["fbclid", "gclid", "mc_cid", "mc_eid", "_hsenc", "_hsmi"];

#[derive(Default)]
struct Node {
    tag: String,
    text: String,
    attrs: Vec<(&'static str, String)>,
    parent: usize,
    kids: Vec<usize>,
}

impl Node {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| v.as_str())
    }
}

pub(crate) struct Doc {
    nodes: Vec<Node>,
    title: String,
}

pub(crate) struct Md {
    pub text: String,
    pub title: String,
}

#[derive(Default)]
struct Cmp {
    tag: Option<String>,
    id: Option<String>,
    classes: Vec<String>,
}

pub(crate) struct Sel(Vec<Vec<Cmp>>);

impl Sel {
    pub(crate) fn parse(src: &str) -> Result<Self, String> {
        let mut alts = Vec::new();
        for part in src.split(',') {
            let mut chain = Vec::new();
            for tok in part.split_whitespace() {
                chain.push(Self::compound(tok)?);
            }
            if chain.is_empty() {
                return Err(format!("empty selector in `{src}`"));
            }
            alts.push(chain);
        }
        Ok(Self(alts))
    }

    fn compound(tok: &str) -> Result<Cmp, String> {
        let mut c = Cmp::default();
        let mut cur = String::new();
        let mut mode = 't';
        for ch in tok.chars().chain(std::iter::once('.')) {
            match ch {
                '#' | '.' => {
                    let v = std::mem::take(&mut cur);
                    match (mode, v.as_str()) {
                        (_, "") | ('t', "*") => {}
                        ('t', _) => c.tag = Some(v.to_ascii_lowercase()),
                        ('#', _) => c.id = Some(v),
                        _ => c.classes.push(v),
                    }
                    mode = ch;
                }
                _ if ch.is_alphanumeric() || matches!(ch, '-' | '_' | '*') => cur.push(ch),
                _ => {
                    return Err(format!(
                        "unsupported selector `{tok}`; use tag, .class, #id, descendant and comma"
                    ));
                }
            }
        }
        Ok(c)
    }

    fn hit(&self, doc: &Doc, id: usize) -> bool {
        self.0.iter().any(|chain| {
            let Some((last, rest)) = chain.split_last() else {
                return false;
            };
            if !last.matches(&doc.nodes[id]) {
                return false;
            }
            let mut at = doc.nodes[id].parent;
            for want in rest.iter().rev() {
                loop {
                    if at == 0 {
                        return false;
                    }
                    let n = &doc.nodes[at];
                    at = n.parent;
                    if want.matches(n) {
                        break;
                    }
                }
            }
            true
        })
    }
}

impl Cmp {
    fn matches(&self, n: &Node) -> bool {
        if n.tag.is_empty() {
            return false;
        }
        self.tag.as_ref().is_none_or(|t| *t == n.tag)
            && self.id.as_deref().is_none_or(|i| n.attr("id") == Some(i))
            && self.classes.iter().all(|c| {
                n.attr("class")
                    .is_some_and(|v| v.split_whitespace().any(|x| x == c))
            })
    }
}

pub(crate) fn convert(html: &str, base: &Url, sel: Option<&Sel>) -> Result<Md, String> {
    let doc = parse(html);
    let mut w = W::new(&doc, base);
    match sel {
        None => w.kids(0),
        Some(sel) => {
            let mut covered = vec![false; doc.nodes.len()];
            let mut roots = Vec::new();
            for id in 1..doc.nodes.len() {
                let p = doc.nodes[id].parent;
                let inside = p != 0 && covered[p];
                let hit = !inside && sel.hit(&doc, id);
                covered[id] = inside || hit;
                if hit {
                    roots.push(id);
                }
            }
            if roots.is_empty() {
                return Err("no element matches the selector".to_owned());
            }
            w.art += 1;
            for id in roots {
                w.blank();
                if DROP.contains(&doc.nodes[id].tag.as_str()) {
                    w.kids(id);
                } else {
                    w.node(id);
                }
            }
        }
    }
    w.blank();
    let mut text = w.out.trim().to_owned();
    text.push('\n');
    Ok(Md {
        text,
        title: doc.title,
    })
}

fn parse(src: &str) -> Doc {
    let b = src.as_bytes();
    let mut nodes = vec![Node::default()];
    let mut stack = vec![0usize];
    let mut title = String::new();
    let mut i = 0;
    while i < b.len() && nodes.len() < MAX_NODES {
        if b[i] != b'<' {
            let j = b[i..]
                .iter()
                .position(|&c| c == b'<')
                .map_or(b.len(), |p| i + p);
            text(&mut nodes, &stack, &src[i..j]);
            i = j;
            continue;
        }
        let rest = &src[i..];
        if rest.starts_with("<!--") {
            i = rest.find("-->").map_or(b.len(), |p| i + p + 3);
        } else if rest.starts_with("<!") || rest.starts_with("<?") {
            i = rest.find('>').map_or(b.len(), |p| i + p + 1);
        } else if let Some(r) = rest.strip_prefix("</") {
            let name = ident(r);
            if name.is_empty() {
                text(&mut nodes, &stack, "<");
                i += 1;
                continue;
            }
            close(&nodes, &mut stack, &name);
            i = rest.find('>').map_or(b.len(), |p| i + p + 1);
        } else if rest.len() > 1 && b[i + 1].is_ascii_alphabetic() {
            let (name, attrs, selfc, end) = open_tag(&rest[1..]);
            i += 1 + end;
            if matches!(name.as_str(), "script" | "style" | "title" | "textarea") {
                let (body, next) = raw(src, i, &name);
                if name == "title" && title.is_empty() {
                    title = decode(body)
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ");
                }
                i = next;
                continue;
            }
            implicit(&nodes, &mut stack, &name);
            let top = *stack.last().unwrap_or(&0);
            let id = nodes.len();
            nodes.push(Node {
                tag: name.clone(),
                attrs,
                parent: top,
                ..Node::default()
            });
            nodes[top].kids.push(id);
            if !selfc && !VOID.contains(&name.as_str()) && stack.len() < MAX_DEPTH {
                stack.push(id);
            }
        } else {
            text(&mut nodes, &stack, "<");
            i += 1;
        }
    }
    Doc { nodes, title }
}

fn text(nodes: &mut Vec<Node>, stack: &[usize], s: &str) {
    if s.is_empty() {
        return;
    }
    let top = *stack.last().unwrap_or(&0);
    let id = nodes.len();
    nodes.push(Node {
        text: decode(s),
        parent: top,
        ..Node::default()
    });
    nodes[top].kids.push(id);
}

fn ident(s: &str) -> String {
    s.chars()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | ':' | '_'))
        .collect::<String>()
        .to_ascii_lowercase()
}

type Attrs = Vec<(&'static str, String)>;

fn open_tag(s: &str) -> (String, Attrs, bool, usize) {
    let name = ident(s);
    let b = s.as_bytes();
    let mut i = name.len();
    let mut attrs = Vec::new();
    let mut selfc = false;
    while i < b.len() {
        match b[i] {
            b'>' => {
                i += 1;
                break;
            }
            b'/' => {
                selfc = b.get(i + 1) == Some(&b'>');
                i += 1;
            }
            c if c.is_ascii_whitespace() => i += 1,
            _ => {
                let st = i;
                while i < b.len()
                    && !b[i].is_ascii_whitespace()
                    && !matches!(b[i], b'=' | b'>' | b'/')
                {
                    i += 1;
                }
                let key = s[st..i].to_ascii_lowercase();
                while i < b.len() && b[i].is_ascii_whitespace() {
                    i += 1;
                }
                let mut val = "";
                if b.get(i) == Some(&b'=') {
                    i += 1;
                    while i < b.len() && b[i].is_ascii_whitespace() {
                        i += 1;
                    }
                    if let Some(&q) = b.get(i).filter(|c| matches!(c, b'"' | b'\'')) {
                        let from = i + 1;
                        let to = b[from..]
                            .iter()
                            .position(|&c| c == q)
                            .map_or(b.len(), |p| from + p);
                        val = &s[from..to];
                        i = (to + 1).min(b.len());
                    } else {
                        let from = i;
                        while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'>' {
                            i += 1;
                        }
                        val = &s[from..i];
                    }
                }
                if let Some(k) = ["id", "class", "href", "src", "alt"]
                    .iter()
                    .find(|k| **k == key)
                {
                    attrs.push((*k, decode(val)));
                }
            }
        }
    }
    (name, attrs, selfc, i)
}

fn raw<'a>(src: &'a str, from: usize, name: &str) -> (&'a str, usize) {
    let b = src.as_bytes();
    let pat = format!("</{name}");
    let p = pat.as_bytes();
    let end = (from..b.len().saturating_sub(p.len() - 1))
        .find(|&k| b[k] == b'<' && b[k..k + p.len()].eq_ignore_ascii_case(p));
    match end {
        Some(k) => {
            let gt = src[k..].find('>').map_or(b.len(), |g| k + g + 1);
            (&src[from..k], gt)
        }
        None => (&src[from..], b.len()),
    }
}

fn close(nodes: &[Node], stack: &mut Vec<usize>, name: &str) {
    let found = stack
        .iter()
        .enumerate()
        .skip(1)
        .rev()
        .take(UNWIND)
        .find(|&(_, &id)| nodes[id].tag == name)
        .map(|(k, _)| k);
    if let Some(k) = found {
        stack.truncate(k);
    }
}

fn implicit(nodes: &[Node], stack: &mut Vec<usize>, name: &str) {
    let (kill, stop): (&[&str], &[&str]) = match name {
        "li" => (&["li"], &["ul", "ol", "menu"]),
        "dt" | "dd" => (&["dt", "dd"], &["dl"]),
        "tr" => (&["tr", "td", "th"], &["table", "thead", "tbody", "tfoot"]),
        "td" | "th" => (&["td", "th"], &["tr", "table"]),
        "thead" | "tbody" | "tfoot" => (&["thead", "tbody", "tfoot", "tr", "td", "th"], &["table"]),
        "option" => (&["option"], &["select"]),
        "p" | "div" | "ul" | "ol" | "dl" | "table" | "pre" | "blockquote" | "section"
        | "article" | "aside" | "header" | "footer" | "nav" | "main" | "form" | "hr"
        | "fieldset" | "figure" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
            (&["p"], &["td", "th", "li", "table", "caption", "button"])
        }
        _ => return,
    };
    let mut cut = None;
    for (k, &id) in stack.iter().enumerate().skip(1).rev().take(16) {
        let t = nodes[id].tag.as_str();
        if kill.contains(&t) {
            cut = Some(k);
            break;
        }
        if stop.contains(&t) {
            break;
        }
    }
    if let Some(k) = cut {
        stack.truncate(k);
    }
}

fn decode(s: &str) -> String {
    if !s.contains('&') {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(p) = rest.find('&') {
        out.push_str(&rest[..p]);
        rest = &rest[p..];
        let hit = rest[1..]
            .find(';')
            .filter(|&e| e <= 10)
            .and_then(|e| entity(&rest[1..=e]).map(|c| (c, e + 2)));
        match hit {
            Some((c, n)) => {
                out.push(c);
                rest = &rest[n..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn entity(name: &str) -> Option<char> {
    if let Some(n) = name.strip_prefix('#') {
        let code = match n.strip_prefix(['x', 'X']) {
            Some(h) => u32::from_str_radix(h, 16).ok()?,
            None => n.parse().ok()?,
        };
        return char::from_u32(code).filter(|c| *c != '\0');
    }
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        "mdash" => '\u{2014}',
        "ndash" => '\u{2013}',
        "hellip" => '\u{2026}',
        "copy" => '\u{a9}',
        "reg" => '\u{ae}',
        "trade" => '\u{2122}',
        "laquo" => '\u{ab}',
        "raquo" => '\u{bb}',
        "rarr" => '\u{2192}',
        "larr" => '\u{2190}',
        "middot" => '\u{b7}',
        "bull" => '\u{2022}',
        "lsquo" => '\u{2018}',
        "rsquo" => '\u{2019}',
        "ldquo" => '\u{201c}',
        "rdquo" => '\u{201d}',
        _ => return None,
    })
}

struct W<'a> {
    doc: &'a Doc,
    base: &'a Url,
    out: String,
    prefix: String,
    bol: bool,
    sp: bool,
    lists: Vec<Option<usize>>,
    art: usize,
}

impl<'a> W<'a> {
    fn new(doc: &'a Doc, base: &'a Url) -> Self {
        Self {
            doc,
            base,
            out: String::new(),
            prefix: String::new(),
            bol: true,
            sp: false,
            lists: Vec::new(),
            art: 0,
        }
    }

    fn sub(&self) -> W<'a> {
        let mut w = W::new(self.doc, self.base);
        w.art = self.art;
        w
    }

    fn nl(&mut self) {
        if !self.out.is_empty() && !self.out.ends_with('\n') {
            self.out.push('\n');
        }
        self.bol = true;
        self.sp = false;
    }

    fn blank(&mut self) {
        self.nl();
        if !self.out.is_empty() && !self.out.ends_with("\n\n") {
            self.out.push('\n');
        }
    }

    fn put(&mut self, s: &str) {
        if self.bol {
            self.out.push_str(&self.prefix);
            self.bol = false;
        } else if self.sp {
            self.out.push(' ');
        }
        self.sp = false;
        self.out.push_str(s);
    }

    fn words(&mut self, t: &str) {
        if t.starts_with(char::is_whitespace) {
            self.sp = true;
        }
        for (k, w) in t.split_whitespace().enumerate() {
            if k > 0 {
                self.sp = true;
            }
            self.put(w);
        }
        if t.ends_with(char::is_whitespace) {
            self.sp = true;
        }
    }

    fn kids(&mut self, id: usize) {
        for &k in &self.doc.nodes[id].kids {
            self.node(k);
        }
    }

    fn inline(&self, id: usize) -> String {
        let mut w = self.sub();
        w.kids(id);
        w.out.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    fn raw(&self, id: usize) -> String {
        let mut out = String::new();
        let mut todo = vec![id];
        while let Some(n) = todo.pop() {
            let node = &self.doc.nodes[n];
            if node.tag.is_empty() {
                out.push_str(&node.text);
            } else if node.tag == "br" {
                out.push('\n');
            } else {
                todo.extend(node.kids.iter().rev());
            }
        }
        out
    }

    fn link(&self, raw: &str) -> Option<String> {
        let raw = raw.trim();
        let low = raw.to_ascii_lowercase();
        if raw.is_empty()
            || raw.starts_with('#')
            || low.starts_with("javascript:")
            || low.starts_with("data:")
        {
            return None;
        }
        let mut u = self.base.join(raw).ok()?;
        if u.query().is_some() {
            let keep: Vec<(String, String)> = u
                .query_pairs()
                .filter(|(k, _)| !k.starts_with("utm_") && !TRACKING.contains(&k.as_ref()))
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect();
            if keep.is_empty() {
                u.set_query(None);
            } else {
                u.query_pairs_mut().clear().extend_pairs(keep);
            }
        }
        Some(u.to_string())
    }

    fn node(&mut self, id: usize) {
        let doc = self.doc;
        let n = &doc.nodes[id];
        if n.tag.is_empty() {
            self.words(&n.text);
            return;
        }
        let tag = n.tag.as_str();
        if DROP.contains(&tag) || (tag == "header" && self.art == 0) {
            return;
        }
        match tag {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let lvl = usize::from(tag.as_bytes()[1] - b'0');
                let inner = self.inline(id);
                if !inner.is_empty() {
                    self.blank();
                    self.put(&format!("{} {inner}", "#".repeat(lvl)));
                    self.blank();
                }
            }
            "p" | "dl" | "figure" | "details" | "address" | "center" => {
                self.blank();
                self.kids(id);
                self.blank();
            }
            "div" | "section" | "figcaption" | "summary" | "fieldset" | "dt" | "dd" | "tr" => {
                self.nl();
                self.kids(id);
                self.nl();
            }
            "article" | "main" => {
                self.art += 1;
                self.nl();
                self.kids(id);
                self.nl();
                self.art -= 1;
            }
            "br" => self.nl(),
            "hr" => {
                self.blank();
                self.put("---");
                self.blank();
            }
            "ul" | "ol" => {
                if self.lists.is_empty() {
                    self.blank();
                } else {
                    self.nl();
                }
                self.lists.push((tag == "ol").then_some(1));
                self.kids(id);
                self.lists.pop();
                if self.lists.is_empty() {
                    self.blank();
                } else {
                    self.nl();
                }
            }
            "li" => {
                self.nl();
                let marker = match self.lists.last_mut() {
                    Some(Some(n)) => {
                        let m = format!("{n}.");
                        *n += 1;
                        m
                    }
                    _ => "-".to_owned(),
                };
                self.put(&marker);
                self.sp = true;
                let keep = self.prefix.len();
                self.prefix.push_str(&" ".repeat(marker.len() + 1));
                self.kids(id);
                self.prefix.truncate(keep);
                self.nl();
            }
            "blockquote" => {
                self.blank();
                let keep = self.prefix.len();
                self.prefix.push_str("> ");
                self.kids(id);
                self.prefix.truncate(keep);
                self.blank();
            }
            "pre" => self.pre(id),
            "code" => {
                let s = self
                    .raw(id)
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                if !s.is_empty() {
                    self.put(&format!("`{s}`"));
                }
            }
            "a" => {
                let inner = self.inline(id);
                let href = n.attr("href").and_then(|h| self.link(h));
                match (inner.is_empty(), href) {
                    (true, _) => {}
                    (false, Some(h)) => self.put(&format!("[{inner}]({h})")),
                    (false, None) => self.words(&inner),
                }
            }
            "img" => {
                let alt = n.attr("alt").unwrap_or("").trim();
                let src = n.attr("src").and_then(|s| self.link(s));
                if let (false, Some(src)) = (alt.is_empty(), src) {
                    self.put(&format!("![{alt}]({src})"));
                }
            }
            "strong" | "b" | "em" | "i" => {
                let inner = self.inline(id);
                if !inner.is_empty() {
                    let m = if matches!(tag, "strong" | "b") {
                        "**"
                    } else {
                        "*"
                    };
                    self.put(&format!("{m}{inner}{m}"));
                }
            }
            "table" => self.table(id),
            _ => self.kids(id),
        }
    }

    fn pre(&mut self, id: usize) {
        let doc = self.doc;
        let n = &doc.nodes[id];
        let lang = std::iter::once(n)
            .chain(n.kids.iter().map(|&k| &doc.nodes[k]))
            .filter_map(|x| x.attr("class"))
            .flat_map(str::split_whitespace)
            .find_map(|c| {
                c.strip_prefix("language-")
                    .or_else(|| c.strip_prefix("lang-"))
            })
            .unwrap_or("")
            .to_owned();
        let code = self.raw(id);
        let code = code.trim_matches('\n');
        let mut fence = "```".to_owned();
        while code.lines().any(|l| l.starts_with(&fence)) {
            fence.push('`');
        }
        self.blank();
        self.put(&format!("{fence}{lang}"));
        self.nl();
        for line in code.lines() {
            self.put(line);
            self.nl();
        }
        self.put(&fence);
        self.blank();
    }

    fn rows(&self, id: usize, rows: &mut Vec<Vec<String>>, depth: usize) {
        for &k in &self.doc.nodes[id].kids {
            let n = &self.doc.nodes[k];
            match n.tag.as_str() {
                "tr" => rows.push(
                    n.kids
                        .iter()
                        .filter(|&&c| matches!(self.doc.nodes[c].tag.as_str(), "td" | "th"))
                        .map(|&c| self.inline(c).replace('|', "\\|"))
                        .collect(),
                ),
                "thead" | "tbody" | "tfoot" if depth < 4 => self.rows(k, rows, depth + 1),
                _ => {}
            }
        }
    }

    fn table(&mut self, id: usize) {
        let mut rows = Vec::new();
        self.rows(id, &mut rows, 0);
        let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
        if cols == 0 {
            self.kids(id);
            return;
        }
        self.blank();
        for (k, mut row) in rows.into_iter().enumerate() {
            row.resize(cols, String::new());
            self.put(&format!("| {} |", row.join(" | ")));
            self.nl();
            if k == 0 {
                self.put(&format!("|{}", " --- |".repeat(cols)));
                self.nl();
            }
        }
        self.blank();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type R = Result<(), Box<dyn std::error::Error>>;

    fn md(html: &str) -> Result<String, Box<dyn std::error::Error>> {
        Ok(convert(html, &Url::parse("https://example.com/a/b")?, None)?.text)
    }

    #[test]
    fn strips_chrome_and_converts_structure() -> R {
        let out = md(
            "<html><head><title>T</title><style>p{}</style></head><body><nav>menu</nav><h1>Hi</h1><p>One <b>two</b> <a href=\"/x?utm_source=a&id=1\">link</a></p><script>alert(1)</script><ul><li>a<li>b</ul><footer>f</footer></body></html>",
        )?;
        assert_eq!(
            out,
            "# Hi\n\nOne **two** [link](https://example.com/x?id=1)\n\n- a\n- b\n"
        );
        Ok(())
    }

    #[test]
    fn code_tables_and_entities() -> R {
        let out = md(
            "<pre><code class=\"language-rs\">fn a() {\n  1 &lt; 2\n}</code></pre><table><tr><th>k</th><th>v</th></tr><tr><td>a|b</td><td>&amp;</td></tr></table>",
        )?;
        assert_eq!(
            out,
            "```rs\nfn a() {\n  1 < 2\n}\n```\n\n| k | v |\n| --- | --- |\n| a\\|b | & |\n"
        );
        Ok(())
    }

    #[test]
    fn data_images_are_dropped_and_comments_ignored() -> R {
        let out = md(
            "<p>x<img src=\"data:image/png;base64,AAAA\" alt=\"pic\"><!-- c --><img src=\"/i.png\" alt=\"logo\"></p>",
        )?;
        assert_eq!(out, "x![logo](https://example.com/i.png)\n");
        Ok(())
    }

    #[test]
    fn selector_picks_elements_and_descendants() -> R {
        let base = Url::parse("https://e.com/")?;
        let html =
            "<div id=a><p class=x>one</p></div><p class=x>two</p><span>three</span><ol><li>x</ol>";
        let pick =
            |s: &str| Sel::parse(s).and_then(|s| convert(html, &base, Some(&s)).map(|m| m.text));
        assert_eq!(pick("#a p")?, "one\n");
        assert_eq!(pick("p.x, span")?, "one\n\ntwo\n\nthree\n");
        assert_eq!(pick("ol")?, "1. x\n");
        assert!(pick("h2").is_err());
        assert!(Sel::parse("a > b").is_err());
        Ok(())
    }

    #[test]
    fn broken_and_deep_markup_does_not_panic_or_blow_up() -> R {
        assert!(md(&("<div>".repeat(50_000) + "x"))?.contains('x'));
        assert!(md(&("<p>a".repeat(20_000) + "<b>z"))?.contains('z'));
        md(&("</x>".repeat(100_000) + "<a href=\"never closed"))?;
        md(&("<".repeat(100_000) + "<script>never closed"))?;
        md(&"<a b='".repeat(10_000))?;
        Ok(())
    }
}
