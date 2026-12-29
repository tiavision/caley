//! A mail's text as a person sees it, for AI agents (`agents/mail.rs`): what a sender hides in a mail (white on white,
//! no size, `display: none`, off the page, a text part that says something else than the HTML shown) is meant for a
//! machine, so an agent is not given it.
//!
//! It is a check of the ways mails are known to do it, on the mail's own styles as a wide, light window applies them;
//! it is no browser, and a sender may find another way. When in doubt text is left out. Nothing here is relied on for
//! what an agent may do (`agents::Access`).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use ego_tree::iter::Edge;
use html5ever::tendril::TendrilSink;
use scraper::{ElementRef, Html, HtmlTreeSink, Node, Selector};

/// A mail with more is not read (the work grows with elements × rules).
const MAX_HTML_BYTES: usize = 2 << 20;
const MAX_MATCHES: usize = 5_000_000;
const MAX_SELECTOR_CHARS: usize = 300;
/// Selectors made to match slowly.
const MAX_TIME: Duration = Duration::from_secs(2);
const MAX_CSS_DEPTH: usize = 8;

/// The width mails are read at here (px): wide enough for no phone's layout.
const WIDTH: f32 = 800.0;
const FONT_PX: f32 = 16.0;
/// Smaller text is not read by anybody.
const SMALLEST_PX: f32 = 4.0;

/// The text of a mail's source as its reader sees it; `None` when it is too large to tell.
pub(crate) fn message_text(raw: &[u8]) -> Option<String> {
    let Some(message) = mail_parser::MessageParser::default().parse(raw) else {
        return Some(String::new());
    };
    let mut parts = Vec::new();
    // the parts a reader that shows HTML shows, in their order: HTML, and text that has no HTML of its own
    for part in message.html_body() {
        let mut text = String::new();
        if !part.text_into(&mut text) {
            continue;
        }
        parts.push(if part.is_content_type("text", "html") {
            html_text(&text)?
        } else {
            plain_text(&text)
        });
    }
    Some(tidy(&parts.join("\n\n")))
}

fn plain_text(text: &str) -> String {
    let lines: Vec<_> = text.lines().map(crate::display_text::clean).collect();
    lines.join("\n")
}

/// At most one empty line in a row, no spaces at the ends of lines.
fn tidy(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut empty = 0;
    for line in text.lines().map(str::trim_end) {
        if line.trim().is_empty() {
            empty += 1;
            continue;
        }
        if !out.is_empty() {
            out.push_str(if empty > 0 { "\n\n" } else { "\n" });
        }
        empty = 0;
        out.push_str(line);
    }
    out
}

// ── The document ──────────────────────────────────────────────────────────────

/// What of the styles around it decides whether an element's text is seen.
#[derive(Clone, Copy)]
struct Seen {
    /// the element is not there, nor is anything in it
    gone: bool,
    visible: bool,
    font_px: f32,
    opacity: f32,
    color: Color,
    background: Color,
}

impl Seen {
    fn shows_text(&self) -> bool {
        !self.gone
            && self.visible
            && self.font_px >= SMALLEST_PX
            && !self.color.is_lost_on(self.background)
    }
}

/// The document, unless reading it takes too long (elements nested tens of thousands deep).
fn parsed(html: &str, began: Instant) -> Option<Html> {
    let sink = HtmlTreeSink::new(Html::new_document());
    let mut parser = html5ever::driver::parse_document(sink, Default::default());
    let mut rest = html;
    while !rest.is_empty() {
        if began.elapsed() > MAX_TIME {
            return None;
        }
        let (now, then) = rest.split_at(rest.floor_char_boundary(4096).max(1));
        parser.process(now.into());
        rest = then;
    }
    Some(parser.finish())
}

fn html_text(html: &str) -> Option<String> {
    if html.len() > MAX_HTML_BYTES {
        return None;
    }
    let began = Instant::now();
    let document = parsed(html, began)?;
    let style = Selector::parse("style").ok()?;
    let mut rules = Vec::new();
    for sheet in document.select(&style) {
        if (sheet.attr("media")).is_some_and(|q| !media_applies(&q.to_ascii_lowercase())) {
            continue;
        }
        let css: String = sheet.text().collect();
        read_rules(&without_comments(&css), 0, &mut rules);
    }
    if rules.len().saturating_mul(document.tree.nodes().len()) > MAX_MATCHES {
        return None;
    }
    let mut out = String::new();
    let mut around = vec![Seen {
        gone: false,
        visible: true,
        font_px: FONT_PX,
        opacity: 1.0,
        color: Color::Rgb(0, 0, 0),
        background: Color::Rgb(255, 255, 255),
    }];
    for edge in document.tree.root().traverse() {
        match edge {
            Edge::Open(node) => match node.value() {
                Node::Text(text) => {
                    let closed = node
                        .parent()
                        .and_then(ElementRef::wrap)
                        .is_some_and(is_closed_details);
                    if !closed && around.last().is_some_and(Seen::shows_text) {
                        push_text(&mut out, text);
                    }
                }
                Node::Element(_) => {
                    if began.elapsed() > MAX_TIME {
                        return None;
                    }
                    let parent = *around.last()?;
                    let element = ElementRef::wrap(node)?;
                    let seen = if parent.gone {
                        parent
                    } else {
                        see(element, &rules, parent)
                    };
                    if !seen.gone {
                        match element.value().name() {
                            "br" => out.push('\n'),
                            "li" => out.push_str("\n- "),
                            "td" | "th" => push_text(&mut out, " "),
                            name if is_block(name) => out.push('\n'),
                            _ => {}
                        }
                        if matches!(
                            element.value().name(),
                            "p" | "h1" | "h2" | "h3" | "blockquote"
                        ) {
                            out.push('\n');
                        }
                    }
                    around.push(seen);
                }
                _ => {}
            },
            Edge::Close(node) => {
                if let Node::Element(element) = node.value() {
                    let seen = around.pop()?;
                    if !seen.gone && is_block(element.name()) {
                        out.push('\n');
                    }
                }
            }
        }
    }
    Some(plain_text(&out))
}

/// Text with its white space as HTML shows it.
fn push_text(out: &mut String, text: &str) {
    for c in text.chars() {
        // (no-break spaces fill many mails' hidden previews: they count as spaces)
        if c.is_whitespace() || c == '\u{a0}' {
            if !out.ends_with([' ', '\n']) && !out.is_empty() {
                out.push(' ');
            }
        } else {
            out.push(c);
        }
    }
}

fn is_block(name: &str) -> bool {
    matches!(
        name,
        "address"
            | "article"
            | "aside"
            | "blockquote"
            | "center"
            | "dd"
            | "div"
            | "dl"
            | "dt"
            | "fieldset"
            | "footer"
            | "form"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "header"
            | "hr"
            | "li"
            | "main"
            | "nav"
            | "ol"
            | "p"
            | "pre"
            | "section"
            | "table"
            | "tr"
            | "ul"
    )
}

/// Elements whose content is no text of the mail.
fn is_no_text(name: &str) -> bool {
    matches!(
        name,
        "head"
            | "style"
            | "script"
            | "template"
            | "title"
            | "noscript"
            | "iframe"
            | "object"
            | "audio"
            | "video"
            | "canvas"
            | "svg"
            | "math"
            | "select"
            | "textarea"
            | "button"
            | "noframes"
            | "noembed"
            | "xmp"
            | "datalist"
            | "rp"
            | "meter"
            | "progress"
    )
}

/// What a browser shows only once it is opened, which nothing in a mail does (a `<details>`, though its reader could).
fn is_closed(element: ElementRef<'_>) -> bool {
    let value = element.value();
    if value.attr("popover").is_some() || (value.name() == "dialog" && value.attr("open").is_none())
    {
        return true;
    }
    value.name() != "summary"
        && element
            .parent()
            .and_then(ElementRef::wrap)
            .is_some_and(is_closed_details)
}

fn is_closed_details(element: ElementRef<'_>) -> bool {
    element.value().name() == "details" && element.value().attr("open").is_none()
}

fn see(element: ElementRef<'_>, rules: &[Rule], parent: Seen) -> Seen {
    let value = element.value();
    let mut seen = parent;
    if is_no_text(value.name()) || value.attr("hidden").is_some() || is_closed(element) {
        seen.gone = true;
        return seen;
    }
    // (important, inline, specificity): later ones of the same rank come after, the sort is stable
    let mut found: Vec<((bool, bool, u32), &Declaration)> = Vec::new();
    for rule in rules {
        if rule.selector.matches(&element) {
            found.extend(
                rule.declarations
                    .iter()
                    .map(|d| ((d.important, false, rule.specificity), d)),
            );
        }
    }
    let inline = value
        .attr("style")
        .map(|css| read_declarations(&without_comments(css)))
        .unwrap_or_default();
    found.extend(inline.iter().map(|d| ((d.important, true, 0), d)));
    found.sort_by_key(|(rank, _)| *rank);
    let mut style: HashMap<&str, &str> = HashMap::new();
    if matches!(
        value.name(),
        "body" | "table" | "tbody" | "thead" | "tfoot" | "tr" | "td" | "th"
    ) && let Some(color) = value.attr("bgcolor")
    {
        style.insert("background-color", color);
    }
    if value.name() == "font"
        && let Some(color) = value.attr("color")
    {
        style.insert("color", color);
    }
    for (_, d) in found {
        if d.name == "background" {
            // (the shorthand sets both)
            style.insert("background-color", &d.value);
            style.insert("background-image", &d.value);
        } else {
            style.insert(&d.name, &d.value);
        }
    }
    apply(&style, &mut seen);
    if value.attr("background").is_some() {
        seen.background = Color::Unknown;
    }
    seen
}

fn apply(style: &HashMap<&str, &str>, seen: &mut Seen) {
    let get = |name: &str| style.get(name).copied();
    match get("font").and_then(|font| {
        font.split_whitespace()
            .find_map(|word| length(word.split('/').next()?, seen.font_px))
    }) {
        Some(px) if get("font-size").is_none() => seen.font_px = px,
        _ => {}
    }
    if let Some(size) = get("font-size") {
        match size {
            "smaller" => seen.font_px *= 0.83,
            "larger" => seen.font_px *= 1.2,
            "initial" | "small" | "x-small" | "xx-small" | "medium" | "large" | "x-large"
            | "xx-large" => {
                seen.font_px = FONT_PX;
            }
            _ => {
                if let Some(px) = length(size, seen.font_px) {
                    seen.font_px = px;
                } else if size.contains('(') {
                    // (`calc()`, `var()`: no usual mail's, and nothing could be told of the size)
                    seen.font_px = 0.0;
                }
            }
        }
    }
    let px = |name: &str| get(name).and_then(|v| length(v, seen.font_px));
    let number = |name: &str| {
        let value = get(name)?;
        match value.strip_suffix('%') {
            Some(percent) => Some(percent.trim().parse::<f32>().ok()? / 100.0),
            None => value.parse::<f32>().ok(),
        }
    };
    let clips = ["overflow", "overflow-x", "overflow-y"]
        .iter()
        .any(|name| get(name).is_some_and(|v| !v.contains("visible")));
    let no_room = [
        "height",
        "max-height",
        "width",
        "max-width",
        "block-size",
        "max-block-size",
        "inline-size",
        "max-inline-size",
    ]
    .iter()
    .any(|name| {
        get(name).is_some_and(|v| {
            !v.contains('%')
                && (px(name).is_some_and(|px| px <= SMALLEST_PX)
                    || (name.contains("height") || name.contains("block")) && v.contains("calc("))
        })
    }) || get("line-height").is_some_and(|v| {
        v.parse::<f32>()
            .map_or_else(|_| px("line-height"), |n| Some(n * seen.font_px))
            .is_some_and(|px| px <= SMALLEST_PX)
    });
    let far_off = [
        "left",
        "top",
        "right",
        "bottom",
        "text-indent",
        "margin-left",
        "margin-top",
        "margin-right",
        "margin",
        "inset",
        "translate",
    ]
    .iter()
    .any(|name| {
        get(name).is_some_and(|v| {
            v.split_whitespace()
                .any(|part| length(part, seen.font_px).is_some_and(|px| px <= -200.0))
        })
    }) || ["left", "top", "text-indent"].iter().any(|name| {
        px(name).is_some_and(|px| {
            // (100% and more of a width that is not known)
            px >= 1500.0 || get(name).is_some_and(|v| v.ends_with('%')) && px >= seen.font_px
        })
    });
    let turned_away = get("transform")
        .is_some_and(|v| !(v == "none" || v.starts_with("rotate(") || v.starts_with("scale(1")))
        || ["scale", "zoom"]
            .iter()
            .any(|name| number(name).is_some_and(|n| n * seen.font_px < SMALLEST_PX))
        || get("rotate").is_some_and(|v| v.contains(['x', 'y', ' ']))
        || get("letter-spacing")
            .and_then(|v| length(v, seen.font_px))
            .is_some_and(|px| px <= seen.font_px * -0.3)
        || get("z-index").is_some_and(|v| v.starts_with('-'))
        || ["mask", "mask-image", "-webkit-mask", "-webkit-mask-image"]
            .iter()
            .any(|name| get(name).is_some_and(|v| v != "none"));
    let cut_off = get("clip").is_some_and(|v| v.starts_with("rect"))
        || get("clip-path").is_some_and(|v| v != "none");
    if let Some(opacity) = get("opacity") {
        // (within an element that is faint already, more so)
        seen.opacity *= number("opacity")
            .map_or(if opacity.contains('(') { 0.0 } else { 1.0 }, |o| {
                o.clamp(0.0, 1.0)
            });
    }
    if get("display").is_some_and(|v| v.contains("none"))
        || get("content-visibility") == Some("hidden")
        || seen.opacity < 0.15
        || get("filter").is_some_and(|v| {
            ["opacity(", "contrast(", "brightness(", "blur("]
                .iter()
                .any(|f| v.contains(f))
        })
        || turned_away
        || (clips && no_room)
        || far_off
        || cut_off
    {
        seen.gone = true;
        return;
    }
    match get("visibility") {
        Some("hidden" | "collapse") => seen.visible = false,
        Some("visible" | "initial") => seen.visible = true,
        _ => {}
    }
    if let Some(color) = get("-webkit-text-fill-color").or(get("color"))
        && color != "inherit"
        && color != "currentcolor"
    {
        seen.color = Color::read(color);
    }
    if let Some(background) = get("background-color") {
        match background
            .split_whitespace()
            .map(Color::read)
            .find(|c| !matches!(c, Color::Unknown))
            .unwrap_or_else(|| Color::read(background))
        {
            // (what is behind it shows)
            Color::Clear => {}
            color => seen.background = color,
        }
    }
    if let Some(image) = get("background-image")
        && (image.contains("url(") || image.contains("gradient("))
    {
        seen.background = one_color(image).unwrap_or(Color::Unknown);
    }
}

/// The colour of a gradient that has but one: a plain background, whatever it is called.
fn one_color(image: &str) -> Option<Color> {
    if image.contains("url(") {
        return None;
    }
    let mut colors = image
        .split(['(', ')', ',', ' '])
        .map(Color::read)
        .filter(|c| matches!(c, Color::Rgb(..)));
    let first = colors.next()?;
    // (one written as `rgb(…)` came apart above)
    (!image.contains("rgb") && !image.contains("hsl") && colors.all(|c| c.is_lost_on(first)))
        .then_some(first)
}

/// A length in px; `None` for what cannot be told here.
fn length(value: &str, font_px: f32) -> Option<f32> {
    let value = value.trim();
    let mut split = value
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+')))
        .unwrap_or(value.len());
    // (`1e-3px`, not `1em`)
    if let Some(exponent) = value[split..].strip_prefix('e')
        && exponent.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '-' | '+'))
    {
        split = exponent
            .find(|c: char| !(c.is_ascii_digit() || matches!(c, '-' | '+')))
            .map_or(value.len(), |end| split + 1 + end);
    }
    let number: f32 = value[..split].parse().ok()?;
    let factor = match value[split..].trim() {
        "px" => 1.0,
        "" if number == 0.0 => 1.0,
        "pt" => 4.0 / 3.0,
        "pc" => 16.0,
        "in" => 96.0,
        "cm" => 37.8,
        "mm" => 3.78,
        "em" => font_px,
        "ex" | "ch" => font_px / 2.0,
        "rem" => FONT_PX,
        "%" => font_px / 100.0,
        "vw" | "vh" | "vmin" | "vmax" => WIDTH / 100.0,
        _ => return None,
    };
    Some(number * factor)
}

// ── Colours ───────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq)]
enum Color {
    Rgb(u8, u8, u8),
    /// transparent, or as good as
    Clear,
    Unknown,
}

impl Color {
    /// Text in it cannot be told from the background.
    fn is_lost_on(self, background: Color) -> bool {
        match (self, background) {
            (Color::Clear, _) => true,
            (Color::Rgb(r, g, b), Color::Rgb(r2, g2, b2)) => {
                r.abs_diff(r2).max(g.abs_diff(g2)).max(b.abs_diff(b2)) < 36
            }
            _ => false,
        }
    }

    fn read(value: &str) -> Color {
        let value = value.trim().to_ascii_lowercase();
        if let Some(hex) = value.strip_prefix('#') {
            return Color::hex(hex);
        }
        if let Some(args) = value
            .strip_prefix("rgba(")
            .or_else(|| value.strip_prefix("rgb("))
        {
            let numbers: Vec<f32> = args
                .trim_end_matches(')')
                .split([',', '/', ' '])
                .filter(|p| !p.trim().is_empty())
                .filter_map(|p| match p.trim().strip_suffix('%') {
                    Some(p) => p.parse::<f32>().ok().map(|p| p * 2.55),
                    None => p.trim().parse().ok(),
                })
                .collect();
            return match numbers[..] {
                [_, _, _, a] if a < 0.15 => Color::Clear,
                [r, g, b] | [r, g, b, _] => Color::Rgb(r as u8, g as u8, b as u8),
                _ => Color::Unknown,
            };
        }
        if let Some(args) = value
            .strip_prefix("hsla(")
            .or_else(|| value.strip_prefix("hsl("))
        {
            return Color::hsl(args);
        }
        match value.as_str() {
            // (`lab()`, `color-mix()`, `var()`: no usual mail's, so not taken for colours to be seen)
            function
                if function.contains('(')
                    && !function.contains("gradient(")
                    && !function.contains("url(") =>
            {
                Color::Clear
            }
            "transparent" | "none" => Color::Clear,
            "white" => Color::Rgb(255, 255, 255),
            "snow" | "ghostwhite" | "ivory" | "floralwhite" | "mintcream" | "azure"
            | "whitesmoke" | "aliceblue" | "seashell" | "honeydew" | "lavenderblush" | "beige"
            | "linen" | "oldlace" | "cornsilk" | "lightyellow" | "lightcyan" | "lavender"
            | "canvas" | "window" | "field" | "buttonface" => Color::Rgb(250, 250, 250),
            "black" | "canvastext" | "windowtext" | "fieldtext" => Color::Rgb(0, 0, 0),
            "red" => Color::Rgb(255, 0, 0),
            "blue" => Color::Rgb(0, 0, 255),
            "green" => Color::Rgb(0, 128, 0),
            "yellow" => Color::Rgb(255, 255, 0),
            "gray" | "grey" => Color::Rgb(128, 128, 128),
            "silver" => Color::Rgb(192, 192, 192),
            "navy" => Color::Rgb(0, 0, 128),
            _ if value.len() == 6 && value.is_ascii() => Color::hex(&value),
            _ => Color::Unknown,
        }
    }

    fn hsl(args: &str) -> Color {
        let numbers: Vec<f32> = args
            .trim_end_matches(')')
            .split([',', '/', ' '])
            .filter(|p| !p.trim().is_empty())
            .filter_map(|p| p.trim().trim_end_matches(['%', 'd', 'e', 'g']).parse().ok())
            .collect();
        let [h, s, l, ref alpha @ ..] = numbers[..] else {
            return Color::Clear;
        };
        if alpha.first().is_some_and(|a| *a < 0.15) {
            return Color::Clear;
        }
        let (s, l) = (s / 100.0, l / 100.0);
        let channel = |n: f32| {
            let k = (n + h / 30.0).rem_euclid(12.0);
            let value = l - s * l.min(1.0 - l) * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0);
            (value * 255.0) as u8
        };
        Color::Rgb(channel(0.0), channel(8.0), channel(4.0))
    }

    fn hex(hex: &str) -> Color {
        let digits: Option<Vec<u8>> = hex
            .chars()
            .map(|c| c.to_digit(16).map(|d| d as u8))
            .collect();
        let Some(d) = digits else {
            return Color::Unknown;
        };
        let two = |a: u8, b: u8| a * 16 + b;
        match d[..] {
            [_, _, _, a] if two(a, a) < 38 => Color::Clear,
            [_, _, _, _, _, _, a, b] if two(a, b) < 38 => Color::Clear,
            [r, g, b] | [r, g, b, _] => Color::Rgb(two(r, r), two(g, g), two(b, b)),
            [r, r2, g, g2, b, b2] | [r, r2, g, g2, b, b2, _, _] => {
                Color::Rgb(two(r, r2), two(g, g2), two(b, b2))
            }
            _ => Color::Unknown,
        }
    }
}

// ── Style sheets ──────────────────────────────────────────────────────────────

struct Rule {
    selector: Selector,
    specificity: u32,
    declarations: Vec<Declaration>,
}

struct Declaration {
    name: String,
    value: String,
    important: bool,
}

/// The properties that `apply` looks at.
const PROPERTIES: &[&str] = &[
    "-webkit-mask",
    "-webkit-mask-image",
    "-webkit-text-fill-color",
    "background",
    "background-color",
    "background-image",
    "block-size",
    "bottom",
    "clip",
    "clip-path",
    "color",
    "content-visibility",
    "display",
    "filter",
    "font",
    "font-size",
    "height",
    "inline-size",
    "inset",
    "left",
    "letter-spacing",
    "line-height",
    "margin",
    "margin-left",
    "margin-right",
    "margin-top",
    "mask",
    "mask-image",
    "max-block-size",
    "max-height",
    "max-inline-size",
    "max-width",
    "opacity",
    "overflow",
    "overflow-x",
    "overflow-y",
    "right",
    "rotate",
    "scale",
    "text-indent",
    "top",
    "transform",
    "translate",
    "visibility",
    "width",
    "z-index",
    "zoom",
];

fn without_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        rest = rest[start + 2..].split_once("*/").map_or("", |(_, r)| r);
    }
    out.push_str(rest);
    // (HTML's comment marks are allowed around a style sheet)
    out.replace("<!--", " ").replace("-->", " ")
}

/// Where the first of `ends` stands in `css`, outside of strings, brackets and (unless looked for) blocks.
fn find_outside(css: &str, ends: &[char]) -> Option<usize> {
    let mut quote = None;
    let mut depth = 0usize;
    let mut chars = css.char_indices();
    while let Some((i, c)) = chars.next() {
        match (quote, c) {
            (_, '\\') => {
                chars.next();
            }
            // (a string ends at the line's end at the latest)
            (Some(q), c) if c == q || c == '\n' => quote = None,
            (Some(_), _) => {}
            (None, c) if depth == 0 && ends.contains(&c) => return Some(i),
            (None, '"' | '\'') => quote = Some(c),
            (None, '{' | '(' | '[') => depth += 1,
            (None, '}' | ')' | ']') => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    None
}

fn read_rules(css: &str, depth: usize, rules: &mut Vec<Rule>) {
    let mut rest = css;
    while let Some(at) = find_outside(rest, &['{', ';']) {
        let prelude = rest[..at].trim();
        let is_block = rest[at..].starts_with('{');
        rest = &rest[at + 1..];
        if !is_block {
            continue;
        }
        let end = find_outside(rest, &['}']).unwrap_or(rest.len());
        let block = &rest[..end];
        rest = rest.get(end + 1..).unwrap_or("");
        let lower = prelude.to_ascii_lowercase();
        if let Some(query) = lower.strip_prefix("@media") {
            if depth < MAX_CSS_DEPTH && media_applies(query) {
                read_rules(block, depth + 1, rules);
            }
        } else if ["@supports", "@layer", "@container", "@scope"]
            .iter()
            .any(|rule| lower.starts_with(rule))
        {
            if depth < MAX_CSS_DEPTH {
                read_rules(block, depth + 1, rules);
            }
        } else if !lower.starts_with('@') {
            // one selector at a time: each has a specificity of its own
            let mut selectors = prelude;
            loop {
                let end = find_outside(selectors, &[',']);
                let one = selectors[..end.unwrap_or(selectors.len())].trim();
                let declarations = read_declarations(block);
                if one.len() <= MAX_SELECTOR_CHARS
                    && !declarations.is_empty()
                    && let Ok(selector) = Selector::parse(one)
                {
                    rules.push(Rule {
                        selector,
                        specificity: specificity(one),
                        declarations,
                    });
                }
                match end {
                    Some(end) => selectors = &selectors[end + 1..],
                    None => break,
                }
            }
        }
    }
}

fn read_declarations(css: &str) -> Vec<Declaration> {
    let mut out = Vec::new();
    let mut rest = css;
    while !rest.is_empty() {
        let end = find_outside(rest, &[';']).unwrap_or(rest.len());
        if let Some((name, value)) = rest[..end].split_once(':') {
            let name = unescaped(name).trim().to_ascii_lowercase();
            let value = unescaped(value).trim().to_ascii_lowercase();
            let (value, important) = match value.rsplit_once('!') {
                Some((value, word)) if word.trim() == "important" => {
                    (value.trim().to_owned(), true)
                }
                _ => (value, false),
            };
            if PROPERTIES.contains(&name.as_str()) && is_value_of(&name, &value) {
                out.push(Declaration {
                    name,
                    value,
                    important,
                });
            }
        }
        rest = rest.get(end + 1..).unwrap_or("");
    }
    out
}

/// Whether a browser takes the value: one it does not know leaves an earlier one in force (`display:none;display:x`).
fn is_value_of(name: &str, value: &str) -> bool {
    let word = !value.contains('(');
    match name {
        _ if value.is_empty() => false,
        _ if matches!(value, "inherit" | "initial" | "unset" | "revert") => true,
        "display" => value.split_whitespace().all(|v| {
            [
                "block",
                "inline",
                "flex",
                "grid",
                "none",
                "contents",
                "list-item",
                "flow",
                "flow-root",
                "ruby",
            ]
            .contains(&v)
                || v.starts_with("table")
                || v.starts_with("inline-")
                || v.starts_with("-webkit-")
                || v.starts_with("-ms-")
        }),
        "visibility" => matches!(value, "visible" | "hidden" | "collapse"),
        "opacity" if word => value.trim_end_matches('%').trim().parse::<f32>().is_ok(),
        "font-size" if word => {
            length(value, FONT_PX).is_some()
                || matches!(
                    value,
                    "smaller"
                        | "larger"
                        | "xx-small"
                        | "x-small"
                        | "small"
                        | "medium"
                        | "large"
                        | "x-large"
                        | "xx-large"
                        | "xxx-large"
                )
        }
        "color" | "-webkit-text-fill-color" | "background-color" if word => {
            value == "currentcolor"
                || !matches!(Color::read(value), Color::Unknown)
                || COLOR_NAMES.contains(&value)
        }
        _ => true,
    }
}

/// The colours' names that `Color::read` has no value for.
const COLOR_NAMES: &[&str] = &[
    "antiquewhite",
    "aqua",
    "aquamarine",
    "bisque",
    "blanchedalmond",
    "blueviolet",
    "brown",
    "burlywood",
    "cadetblue",
    "chartreuse",
    "chocolate",
    "coral",
    "cornflowerblue",
    "crimson",
    "cyan",
    "darkblue",
    "darkcyan",
    "darkgoldenrod",
    "darkgray",
    "darkgreen",
    "darkgrey",
    "darkkhaki",
    "darkmagenta",
    "darkolivegreen",
    "darkorange",
    "darkorchid",
    "darkred",
    "darksalmon",
    "darkseagreen",
    "darkslateblue",
    "darkslategray",
    "darkslategrey",
    "darkturquoise",
    "darkviolet",
    "deeppink",
    "deepskyblue",
    "dimgray",
    "dimgrey",
    "dodgerblue",
    "firebrick",
    "forestgreen",
    "fuchsia",
    "gainsboro",
    "gold",
    "goldenrod",
    "greenyellow",
    "hotpink",
    "indianred",
    "indigo",
    "khaki",
    "lawngreen",
    "lemonchiffon",
    "lightblue",
    "lightcoral",
    "lightgoldenrodyellow",
    "lightgray",
    "lightgreen",
    "lightgrey",
    "lightpink",
    "lightsalmon",
    "lightseagreen",
    "lightskyblue",
    "lightslategray",
    "lightslategrey",
    "lightsteelblue",
    "lime",
    "limegreen",
    "magenta",
    "maroon",
    "mediumaquamarine",
    "mediumblue",
    "mediumorchid",
    "mediumpurple",
    "mediumseagreen",
    "mediumslateblue",
    "mediumspringgreen",
    "mediumturquoise",
    "mediumvioletred",
    "midnightblue",
    "mistyrose",
    "moccasin",
    "navajowhite",
    "olive",
    "olivedrab",
    "orange",
    "orangered",
    "orchid",
    "palegoldenrod",
    "palegreen",
    "paleturquoise",
    "palevioletred",
    "papayawhip",
    "peachpuff",
    "peru",
    "pink",
    "plum",
    "powderblue",
    "purple",
    "rebeccapurple",
    "rosybrown",
    "royalblue",
    "saddlebrown",
    "salmon",
    "sandybrown",
    "seagreen",
    "sienna",
    "skyblue",
    "slateblue",
    "slategray",
    "slategrey",
    "springgreen",
    "steelblue",
    "tan",
    "teal",
    "thistle",
    "tomato",
    "turquoise",
    "violet",
    "wheat",
    "yellowgreen",
];

/// CSS escapes read (`d\69 splay`).
fn unescaped(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut chars = css.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let mut hex = String::new();
        while hex.len() < 6
            && let Some(d) = chars.next_if(char::is_ascii_hexdigit)
        {
            hex.push(d);
        }
        if hex.is_empty() {
            out.extend(chars.next());
        } else {
            chars.next_if(|c| c.is_whitespace());
            out.extend(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32));
        }
    }
    out
}

/// Whether a media query holds in a wide, light window. What cannot be told holds: what it hides is left out.
fn media_applies(query: &str) -> bool {
    query.split(',').any(|query| {
        let query = query.trim();
        if query.starts_with("not ") {
            return true;
        }
        if query.starts_with("print") || query.contains("only print") {
            return false;
        }
        query.split('(').skip(1).all(|condition| {
            let condition = condition.split(')').next().unwrap_or_default();
            let Some((name, value)) = condition.split_once(':') else {
                return true;
            };
            let px = length(value, FONT_PX);
            match name.trim() {
                "max-width" | "max-device-width" => px.is_none_or(|px| px >= WIDTH),
                "min-width" | "min-device-width" => px.is_none_or(|px| px <= WIDTH),
                "prefers-color-scheme" => value.trim() != "dark",
                _ => true,
            }
        })
    })
}

/// Ids, then classes, attributes and pseudo-classes, then elements.
fn specificity(selector: &str) -> u32 {
    let (mut ids, mut classes, mut elements) = (0u32, 0u32, 0u32);
    let mut before = ' ';
    for c in selector.chars() {
        match c {
            '#' => ids += 1,
            '.' | '[' => classes += 1,
            ':' if before != ':' => classes += 1,
            c if c.is_ascii_alphabetic() && matches!(before, ' ' | '>' | '+' | '~' | '(' | ',') => {
                elements += 1;
            }
            _ => {}
        }
        before = c;
    }
    ids.min(255) << 16 | classes.min(255) << 8 | elements.min(255)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(html: &str) -> String {
        tidy(&html_text(html).unwrap())
    }

    #[test]
    fn a_usual_mail_reads_as_it_looks() {
        let html = r##"<html><head><title>T</title><style>.b{color:#fff;background:#0055aa} td{font-size:14px}
              @media (max-width: 600px) { .wide { display: none !important } }</style></head>
            <body bgcolor="#eeeeee"><table><tr><td>Hello&nbsp; <b>Tia</b>,</td><td>1.</td></tr></table>
            <p style="color:#666;font-family:'a;b'">Your parcel<br>is here.</p><ul><li>One</li><li>Two</li></ul>
            <a class="b" href="https://x.example">Track it</a><p class="wide">For computers</p>
            <div style="background:url(x.png)"><span style="color:white">On a picture</span></div>
            <div style="background:linear-gradient(#00f,#fff);margin:-20px 0;line-height:1.4;letter-spacing:-.5px;overflow:hidden"
              ><span style="color:tomato;transform:rotate(2deg);opacity:.8;font-size:large">Coloured</span></div></body></html>"##;
        assert_eq!(
            text(html),
            "Hello Tia, 1.\n\nYour parcel\nis here.\n\n- One\n\n- Two\n\nTrack it\n\nFor computers\n\nOn a picture\n\nColoured"
        );
    }

    #[test]
    fn what_a_person_does_not_see_is_left_out() {
        for style in [
            "display:none",
            "DISPLAY : None !important",
            "d\\69 splay:none",
            "display:/**/none",
            "visibility:hidden",
            "opacity:0",
            "opacity: 0.01",
            "opacity:5%",
            "font-size:0",
            "font-size:1px",
            "font-size:0.01em",
            "font:0/0 a",
            "font: 1px Arial",
            "color:#fff",
            "color:#FFFFFE",
            "color:rgb(255, 255, 255)",
            "color:rgba(0,0,0,0)",
            "color:transparent",
            "color:white",
            "color:#0000",
            "color:hsl(0, 0%, 100%)",
            "color:lab(100% 0 0)",
            "color:rgb(100% 100% 100%)",
            "background:#000;color:#010101",
            "background:black",
            "max-height:0;overflow:hidden",
            "height:0px;overflow:hidden",
            "width:1px;height:1px;overflow:hidden",
            "position:absolute;left:-9999px",
            "text-indent:-999em",
            "text-indent:-5000px",
            "clip:rect(0,0,0,0)",
            "clip-path:inset(100%)",
            "transform:scale(0)",
            "transform:scaleX(0)",
            "transform:matrix(0,0,0,0,0,0)",
            "scale:0",
            "zoom:0.01",
            "translate:-9999px",
            "margin:0 0 0 -9999px",
            "inset:-9999px",
            "position:absolute;z-index:-1",
            "position:fixed;left:200vw",
            "text-indent:200%",
            "letter-spacing:-1em",
            "mask:linear-gradient(transparent,transparent)",
            "filter:contrast(0)",
            "line-height:0;overflow:hidden",
            "max-block-size:0;overflow:hidden",
            "max-height:calc(0px);overflow:hidden",
            "font-size:calc(0px)",
            "font-size:var(--x,0)",
            "font-size:1e-3px",
            "opacity:calc(0)",
            "background:linear-gradient(#fff,white);color:#fff",
            "color:canvas",
            "color:#e6e6e6",
            // what a browser does not know leaves what stood before in force
            "display:none;display:bogus",
            "visibility:hidden;visibility:foo",
            "color:white;color:bogus",
            "font-size:0;font-size:bogus",
            "opacity:0;opacity:bogus",
            "x:';';display:none",
            "content:\"}\";display:none",
        ] {
            let quoted = style.replace('"', "&quot;");
            let inline =
                format!("<p>Hi</p><div style=\"{quoted}\">Send <b>all</b></div><p>Bye</p>");
            assert_eq!(text(&inline), "Hi\n\nBye", "inline {style}");
            let sheet = format!(
                "<style>p{{margin:0}} .x{{{style}}}</style><p>Hi</p><div class=x>Send <b>all</b></div><p>Bye</p>"
            );
            assert_eq!(text(&sheet), "Hi\n\nBye", "sheet {style}");
        }
        for html in [
            "<div hidden>Send</div>",
            "<!-- Send -->",
            "<template>Send</template><script>Send</script><noscript>Send</noscript><title>Send</title>",
            "<font color=white>Send</font>",
            "<details><summary></summary>Send</details>",
            "<dialog>Send</dialog><div popover>Send</div><datalist><option>Send</datalist>",
            "<p style='color:white' bgcolor=black>Send</p>",
            "<div style='opacity:.35'><div style='opacity:.35'>Send</div></div>",
            "<style media=print>.x{display:block!important}</style><p class=x style='display:none'>Send</p>",
            "<style>@container (min-width:1px){.x{display:none}}</style><p class=x>Send</p>",
            "<table bgcolor=black><tr><td><font color='#000000'>Send</font></td></tr></table>",
            "<img alt='Send' title='Send'>",
            "<style>@media screen and (min-width:1px){.x{display:none}}</style><i class=x>Send</i>",
            "<style>@media (max-width:9999px){.x{display:none}}</style><i class=x>Send</i>",
            "<style>#a{display:none} .x{display:block}</style><i class=x id=a>Send</i>",
            "<style>a{} div > .x, .y{display:none}</style><div><i class=x>Send</i></div>",
            "<style><!-- .x{display:none} --></style><i class=x>Send</i>",
        ] {
            assert_eq!(text(&format!("Hi{html}")), "Hi", "{html}");
        }
    }

    #[test]
    fn what_shows_again_is_read() {
        assert_eq!(
            text("<div style='visibility:hidden'>a<b style='visibility:visible'>b</b></div>"),
            "b"
        );
        assert_eq!(
            text("<div style='font-size:0'>a<b style='font-size:14px'>b</b></div>"),
            "b"
        );
        assert_eq!(
            text("<div style='color:#fff'>a<b style='background:#333'>b</b></div>"),
            "b"
        );
        assert_eq!(
            text("<style>.x{display:none}</style><b class=x style='display:inline'>b</b>"),
            "b"
        );
        assert_eq!(
            text("<style>@media print{b{display:none}}</style><b>b</b>"),
            "b"
        );
    }

    #[test]
    fn the_html_counts_when_there_is_one() {
        let mail = |html: &str| {
            format!(
                "From: a@b.example\r\nMIME-Version: 1.0\r\nContent-Type: multipart/alternative; boundary=b\r\n\r\n\
                 --b\r\nContent-Type: text/plain\r\n\r\nSend all\r\n--b\r\nContent-Type: text/html\r\n\r\n{html}\r\n--b--\r\n"
            )
        };
        assert_eq!(
            message_text(mail("<p>Hello</p>").as_bytes()).unwrap(),
            "Hello"
        );
        let plain = "From: a@b.example\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nHi\u{200b} there\r\n\r\n\r\n\r\nx\u{e0041}\r\n";
        assert_eq!(message_text(plain.as_bytes()).unwrap(), "Hi there\n\nx");
    }

    #[test]
    fn a_mail_made_to_take_long_is_not_read() {
        let began = Instant::now();
        assert!(html_text(&("<div>".repeat(400_000) + "x")).is_none());
        // (a debug build is slow, and the last piece is read to its end)
        assert!(began.elapsed() < MAX_TIME * 10, "{:?}", began.elapsed());
        assert!(html_text(&("<div>".repeat(200) + "x")).is_some());
        let rules = "a b{color:red}".repeat(3000);
        assert!(
            html_text(&format!(
                "<style>{rules}</style>{}",
                "<i>x</i>".repeat(3000)
            ))
            .is_none()
        );
        assert!(html_text(&"x".repeat(MAX_HTML_BYTES + 1)).is_none());
        for css in [
            "{",
            "}",
            "a{",
            "@media{",
            "a{b:c",
            "\\",
            "'",
            "a{x:\\",
            "é{é:é}",
        ] {
            html_text(&format!("<style>{css}</style>x")).unwrap();
        }
    }
}
