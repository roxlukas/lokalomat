//! A web page as Markdown for the model (the computer's side of `web_fetch`, ADR 0051):
//! the main part only, no menus, footers, forms or pictures, links made absolute.
//! Same rules as `pageToMarkdown` in the phone's `tools.ts`.

use scraper::{Html, Selector};

/// Left out of the page: they cost tokens and say nothing about the content.
const SKIP: &[&str] = &[
    "script", "style", "noscript", "nav", "header", "footer", "aside", "form", "button", "img",
    "picture", "svg", "video", "audio", "iframe", "template", "canvas",
];

pub fn page_to_markdown(html: &str, base: &str) -> String {
    let doc = Html::parse_document(html);
    let title = select_first(&doc, "title")
        .map(|t| t.text().collect::<String>().trim().to_owned())
        .unwrap_or_default();
    // The page's main part when it marks one; a single article; else the whole body
    // (a list of article cards is the page itself, not its first card).
    let articles = Selector::parse("article")
        .map(|s| doc.select(&s).count())
        .unwrap_or(0);
    let root = select_first(&doc, "main")
        .or_else(|| select_first(&doc, "[role=\"main\"]"))
        .or_else(|| {
            if articles == 1 {
                select_first(&doc, "article")
            } else {
                None
            }
        })
        .or_else(|| select_first(&doc, "body"));
    let inner = root
        .map(|r| r.inner_html())
        .unwrap_or_else(|| html.to_owned());
    let converter = htmd::HtmlToMarkdown::builder()
        .skip_tags(SKIP.to_vec())
        .build();
    let body = converter.convert(&inner).unwrap_or_default();
    let body = absolute_links(body.trim(), base);
    let body = collapse_blank_lines(&body);
    if title.is_empty() || body.starts_with("# ") {
        body
    } else {
        format!("# {title}\n\n{body}")
    }
}

fn select_first<'a>(doc: &'a Html, css: &str) -> Option<scraper::ElementRef<'a>> {
    Selector::parse(css)
        .ok()
        .and_then(|s| doc.select(&s).next())
}

/// `[text](/a)` → `[text](https://site/a)`; `#anchors` and other schemes lose the link.
fn absolute_links(md: &str, base: &str) -> String {
    let base = url::Url::parse(base).ok();
    let mut out = String::with_capacity(md.len());
    let mut rest = md;
    while let Some(at) = rest.find("](") {
        out.push_str(&rest[..at]);
        let after = &rest[at + 2..];
        let Some(end) = after.find(')') else {
            out.push_str(&rest[at..]);
            return out;
        };
        let target = after[..end].trim();
        // A title after the address (`(url "title")`) is dropped.
        let href = target.split_whitespace().next().unwrap_or("");
        let resolved = base
            .as_ref()
            .and_then(|b| b.join(href).ok())
            .filter(|u| matches!(u.scheme(), "http" | "https") && !href.starts_with('#'));
        match resolved {
            Some(u) => {
                out.push_str("](");
                out.push_str(u.as_str());
                out.push(')');
            }
            None => {
                // Keep the text, drop the link: `[text]`.
                out.push(']');
                if let Some(open) = out.rfind('[') {
                    out.remove(open);
                    out.pop();
                }
            }
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

fn collapse_blank_lines(text: &str) -> String {
    let mut out = String::new();
    let mut blank = 0;
    for line in text.lines() {
        if line.trim().is_empty() {
            blank += 1;
            if blank > 1 {
                continue;
            }
            out.push('\n');
        } else {
            blank = 0;
            out.push_str(line.trim_end());
            out.push('\n');
        }
    }
    out.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_main_part_with_absolute_links() {
        let md = page_to_markdown(
            r##"<html><head><title>Strona</title></head><body><nav><a href="/">Menu</a></nav><main><h2>Tytuł</h2><p>Tekst <a href="../c">dalej</a> <a href="#top">góra</a></p><img src="x.png"></main><footer>stopka</footer></body></html>"##,
            "https://e.pl/a/b",
        );
        assert_eq!(
            md,
            "# Strona\n\n## Tytuł\n\nTekst [dalej](https://e.pl/c) góra"
        );
    }

    #[test]
    fn keeps_a_page_of_article_cards_whole() {
        let md = page_to_markdown(
            "<body><h1>Firma</h1><article><h3>Jeden</h3></article><article><h3>Dwa</h3></article></body>",
            "https://e.pl/",
        );
        assert!(md.contains("# Firma"), "{md}");
        assert!(md.contains("### Dwa"), "{md}");
    }
}
