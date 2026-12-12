//! FORK(mermaid): Mermaid diagrams drawn natively, for mods.
//!
//! `mermaidSvg(source, colors?)` in `defaults/herdr.d.ts` reaches [`svg_future`]
//! through one seam in `src/mods.rs`. It is made for the Doc pane, which shows
//! each ```mermaid block in Read as the SVG this returns. Drawing runs on one worker thread
//! (`mermaid-rs-renderer`: pure Rust, no browser or Node), so a large diagram
//! never holds the window and at most one core is ever busy with diagrams.
//!
//! Diagram text comes from documents, and the renderer copies `style`/`linkStyle`
//! values into the SVG raw, so [`check_markup`] parses the output and refuses any
//! that carries elements or links an image should not (`<image>`, `<script>`,
//! `on*=`, outside `href`s, `url(` that isn't `#`). GPUI's SVG loader reads local
//! files for `<image href>`, which is why this check exists. (It also refuses the
//! C4 Person shape, which the renderer draws as an `<image>`.)

use herdr_shell::{HostError, HostValue};
use mermaid_rs_renderer::{LayoutConfig, Theme, compute_layout, parse_mermaid_strict, render_svg};

/// The longest diagram text drawn; longer text is refused with a note.
pub const MAX_SOURCE: usize = 16 * 1024;
/// The most lines drawn.
pub const MAX_LINES: usize = 200;
/// The most shapes and links drawn. Layout time grows fast with links: a dense
/// 100-link graph takes about 3 s, 150 links about 7 s, and a drawing can't be
/// cancelled once started. Under all the caps here typical diagrams draw in
/// 1-3 s; the worst found (a hub with a very long label and 80 links) takes
/// about 15 s, on the one worker.
pub const MAX_NODES: usize = 300;
pub const MAX_EDGES: usize = 80;
/// The most label text across all shapes and links (other text, such as notes and
/// titles, is bounded by [`MAX_SOURCE`] and drew fast in testing). Long labels slow layout as
/// much as links do.
pub const MAX_LABEL_BYTES: usize = 4 * 1024;
/// The most `&` on one line. `a & b --> c & d` makes every pairing a link, each
/// with its own copy of the label, while parsing: unchecked, one line can ask
/// for gigabytes before any count after parsing runs.
pub const MAX_FANOUT: usize = 8;
/// The most ancestors an element may have (the document root and the element itself count).
const MAX_DEPTH: usize = 24;
/// The most columns (and widest span) in a block diagram.
pub const MAX_COLUMNS: usize = 64;
/// The largest SVG handed back.
const MAX_SVG: usize = 2 * 1024 * 1024;
/// Diagrams waiting for the worker; more are refused rather than queued forever.
#[cfg(not(test))]
const QUEUE: usize = 16;

/// Colors a caller may set: each a CSS color, as the mod's theme gives it.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Colors {
    pub dark: bool,
    pub fill: Option<String>,
    pub border: Option<String>,
    pub line: Option<String>,
    pub text: Option<String>,
    pub background: Option<String>,
    pub font: Option<String>,
}

impl Colors {
    /// Reads `{dark, fill, border, line, text, background, font}`; anything else is ignored.
    pub fn from_host(v: Option<&HostValue>) -> Self {
        let s = |key: &str| {
            v.and_then(|o| o.get(key))
                .and_then(HostValue::as_str)
                .filter(|c| is_color(c) || key == "font")
                .map(str::to_owned)
        };
        Colors {
            dark: v
                .and_then(|o| o.get("dark"))
                .and_then(HostValue::as_bool)
                .unwrap_or(false),
            fill: s("fill"),
            border: s("border"),
            line: s("line"),
            text: s("text"),
            background: s("background"),
            font: s("font").filter(|f| is_font(f)),
        }
    }

    fn theme(&self) -> Theme {
        let mut t = if self.dark {
            Theme::dark()
        } else {
            Theme::modern()
        };
        if let Some(c) = &self.fill {
            t.primary_color = c.clone();
            t.secondary_color = c.clone();
            t.sequence_actor_fill = c.clone();
            t.sequence_note_fill = c.clone();
        }
        if let Some(c) = &self.border {
            t.primary_border_color = c.clone();
            t.sequence_actor_border = c.clone();
            t.sequence_note_border = c.clone();
            t.cluster_border = c.clone();
        }
        if let Some(c) = &self.line {
            t.line_color = c.clone();
            t.sequence_actor_line = c.clone();
        }
        if let Some(c) = &self.text {
            t.primary_text_color = c.clone();
            t.text_color = c.clone();
        }
        if let Some(c) = &self.background {
            t.background = c.clone();
            t.edge_label_background = c.clone();
            t.cluster_background = c.clone();
        }
        if let Some(f) = &self.font {
            t.font_family = f.clone();
        }
        t
    }
}

/// A CSS color the theme may carry into SVG attributes: `#rgb`, `#rrggbb`, `#rrggbbaa`,
/// `transparent`, or a plain color name. Anything else (quotes, brackets, `url(`) is dropped.
fn is_color(c: &str) -> bool {
    match c.strip_prefix('#') {
        Some(hex) => {
            matches!(hex.len(), 3 | 4 | 6 | 8) && hex.bytes().all(|b| b.is_ascii_hexdigit())
        }
        None => !c.is_empty() && c.len() <= 32 && c.bytes().all(|b| b.is_ascii_alphabetic()),
    }
}

/// Every style string the parser kept: `style`, `classDef`, `linkStyle`, C4 element and
/// relation colors, sequence box colors. Each goes into an SVG attribute as written.
/// Re-audit against the renderer's `ir.rs` and `render.rs` on any version bump: a new field
/// written unescaped needs adding here.
fn style_values(graph: &mermaid_rs_renderer::Graph) -> impl Iterator<Item = &str> {
    let mut values: Vec<&Option<String>> = Vec::new();
    for s in graph
        .class_defs
        .values()
        .chain(graph.node_styles.values())
        .chain(graph.subgraph_styles.values())
    {
        values.extend([
            &s.fill,
            &s.stroke,
            &s.text_color,
            &s.stroke_dasharray,
            &s.line_color,
        ]);
    }
    for s in graph
        .edge_styles
        .values()
        .chain(graph.edge_style_default.iter())
    {
        values.extend([&s.stroke, &s.dasharray, &s.label_color]);
    }
    for s in &graph.c4.shapes {
        values.extend([&s.bg_color, &s.border_color, &s.font_color]);
    }
    for s in &graph.c4.boundaries {
        values.extend([&s.bg_color, &s.border_color, &s.font_color]);
    }
    for s in &graph.c4.rels {
        values.extend([&s.line_color, &s.text_color]);
    }
    values.extend(graph.sequence_boxes.iter().map(|b| &b.color));
    values.into_iter().filter_map(|v| v.as_deref())
}

/// Label text the renderer writes without escaping: pie slices and quadrant chart text.
/// Re-audit `render.rs` for unescaped text on any renderer version bump.
fn raw_labels(graph: &mermaid_rs_renderer::Graph) -> impl Iterator<Item = &str> {
    let q = &graph.quadrant;
    let quadrant = [
        &q.title,
        &q.x_axis_left,
        &q.x_axis_right,
        &q.y_axis_bottom,
        &q.y_axis_top,
    ]
    .into_iter()
    .chain(q.quadrant_labels.iter())
    .filter_map(|l| l.as_deref())
    .chain(q.points.iter().map(|p| p.label.as_str()));
    graph
        .pie_slices
        .iter()
        .map(|s| s.label.as_str())
        .chain(graph.pie_title.as_deref())
        .chain(quadrant)
}

/// Every dash pattern the parser kept (`stroke-dasharray`).
fn dash_values(graph: &mermaid_rs_renderer::Graph) -> impl Iterator<Item = &str> {
    let nodes = graph
        .class_defs
        .values()
        .chain(graph.node_styles.values())
        .chain(graph.subgraph_styles.values());
    let edges = graph
        .edge_styles
        .values()
        .chain(graph.edge_style_default.iter());
    nodes
        .filter_map(|s| s.stroke_dasharray.as_deref())
        .chain(edges.filter_map(|s| s.dasharray.as_deref()))
}

/// A dash pattern of numbers each 1 or more (or `none`): tiny dashes make the image renderer
/// spend seconds on one line.
fn is_dasharray(v: &str) -> bool {
    v.trim().eq_ignore_ascii_case("none")
        || v.split([' ', ',']).filter(|n| !n.is_empty()).all(|n| {
            n.trim_end_matches("px")
                .parse::<f32>()
                .is_ok_and(|n| n >= 1.0)
        })
}

/// A style value that can't leave its attribute: letters, digits, spaces and `#.,()%-`
/// (`#f9f`, `rgb(1, 2, 3)`, `5 5`, `url(#id)`). No quotes, brackets, `&`, `;` or `\`.
fn is_style_value(v: &str) -> bool {
    v.len() <= 80
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b" #.,()%-".contains(&b))
}

/// A font list for the SVG's `<style>`: names, spaces, commas and quotes only, so it
/// can't close the CSS rule it lands in.
fn is_font(f: &str) -> bool {
    !f.is_empty()
        && f.len() <= 120
        && f.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b" ,'_-".contains(&b))
}

/// Draws `source` as an SVG document, or says why it can't (the parser's message).
/// Nothing in here can take the worker down: a panic anywhere is a failed diagram.
pub fn svg(source: &str, colors: &Colors) -> Result<String, String> {
    if source.len() > MAX_SOURCE {
        return Err(format!("the diagram is over {} KB", MAX_SOURCE / 1024));
    }
    if source.lines().count() > MAX_LINES {
        return Err(format!("the diagram is over {MAX_LINES} lines"));
    }
    if source
        .lines()
        .any(|line| line.matches('&').count() > MAX_FANOUT)
    {
        return Err(format!("a line joins over {MAX_FANOUT} shapes with &"));
    }
    let theme = colors.theme();
    let draw = || {
        let parsed = parse_mermaid_strict(source).map_err(|e| first_line(&e.to_string()))?;
        let graph = &parsed.graph;
        // The renderer copies style values into SVG attributes unescaped, so a quote or bracket
        // in one writes markup. Checked on the parsed values, so the check reads exactly what
        // the parser kept, however the statement was spelled.
        // Pie and quadrant labels reach the SVG unescaped (renderer 0.3.1): a `<` there writes
        // markup the output check can't fully price, and a bare `&` breaks the document.
        if raw_labels(graph).any(|l| l.contains(['<', '&'])) {
            return Err(
                "a pie or quadrant label has a `<` or `&`, which this drawing can't show"
                    .to_owned(),
            );
        }
        if let Some(bad) = dash_values(graph).find(|v| !is_dasharray(v)) {
            return Err(format!(
                "the dash pattern {:?} can't be drawn: use dashes of 1 or more",
                bad.chars().take(40).collect::<String>()
            ));
        }
        if let Some(bad) = style_values(graph).find(|v| !is_style_value(v)) {
            return Err(format!(
                "the style value {:?} can't be drawn: use colors, numbers and plain names",
                bad.chars().take(40).collect::<String>()
            ));
        }
        // Size is checked after parsing: one line can hold many links (`a & b --> c & d`).
        let c4 = &graph.c4;
        if graph.nodes.len() + c4.shapes.len() + c4.boundaries.len() > MAX_NODES
            || graph.edges.len() + c4.rels.len() > MAX_EDGES
        {
            return Err(format!(
                "the diagram has over {MAX_NODES} shapes or {MAX_EDGES} links"
            ));
        }
        // A block diagram's `columns N` and `id:N` spans size arrays in layout: a huge
        // N aborts the app on allocation or spins for minutes.
        if let Some(block) = &graph.block {
            let widest = block
                .nodes
                .iter()
                .map(|n| n.span)
                .chain(block.columns)
                .max()
                .unwrap_or(0);
            if widest > MAX_COLUMNS || block.nodes.len() > MAX_NODES {
                return Err(format!(
                    "the block diagram is over {MAX_COLUMNS} columns or {MAX_NODES} blocks"
                ));
            }
        }
        // C4 layout walks boundaries by parent id with no cycle guard: a boundary that
        // reuses an id (the parser's own root is `global`) recurses until the stack overflows,
        // which aborts the app instead of failing the diagram.
        let mut boundary_ids = std::collections::HashSet::new();
        if !c4
            .boundaries
            .iter()
            .all(|b| boundary_ids.insert(b.id.as_str()))
        {
            return Err("two C4 boundaries share an id (`global` is taken)".to_owned());
        }
        let c4_labels = c4
            .shapes
            .iter()
            .flat_map(|s| {
                [
                    Some(&s.label),
                    s.type_label.as_ref(),
                    s.techn.as_ref(),
                    s.descr.as_ref(),
                ]
            })
            .chain(c4.boundaries.iter().flat_map(|b| {
                [
                    Some(&b.label),
                    Some(&b.boundary_type),
                    b.descr.as_ref(),
                    None,
                ]
            }))
            .chain(
                c4.rels
                    .iter()
                    .flat_map(|r| [Some(&r.label), r.techn.as_ref(), r.descr.as_ref(), None]),
            )
            .map(|l| l.map_or(0, String::len))
            .sum::<usize>();
        let labels: usize = c4_labels
            + graph.nodes.values().map(|n| n.label.len()).sum::<usize>()
            + graph
                .edges
                .iter()
                .flat_map(|e| [&e.label, &e.start_label, &e.end_label])
                .map(|l| l.as_ref().map_or(0, String::len))
                .sum::<usize>();
        if labels > MAX_LABEL_BYTES {
            return Err(format!(
                "the diagram's labels are over {} KB",
                MAX_LABEL_BYTES / 1024
            ));
        }
        let layout_config = LayoutConfig::default();
        let layout = compute_layout(graph, &theme, &layout_config);
        let svg = render_svg(&layout, &theme, &layout_config);
        if svg.len() > MAX_SVG {
            return Err("the drawing is too large".to_owned());
        }
        check_markup(&svg)?;
        // Only a checked drawing may show as a `data:` image in a mod's TextView.
        herdr_shell::allow_drawing(svg.as_bytes());
        Ok(svg)
    };
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(draw))
        .unwrap_or_else(|_| Err("the diagram couldn't be drawn".to_owned()))
}

/// Refuses an SVG that does more than draw shapes and text: script or embedding
/// elements, `on*` handlers, links other than `#id` and http(s), `url(` that
/// points outside the document, or a style import. Diagram text reaches the SVG
/// through the renderer's unescaped style values, so this checks the output, not
/// the input, with a real XML parser (entities resolved, quotes respected).
/// Output that doesn't parse is refused too.
pub fn check_markup(svg: &str) -> Result<(), String> {
    // Only what the renderer draws with. Anything else came in through diagram text.
    const ELEMENTS: [&str; 20] = [
        "svg",
        "g",
        "rect",
        "path",
        "line",
        "polyline",
        "polygon",
        "circle",
        "ellipse",
        "text",
        "tspan",
        "title",
        "desc",
        "defs",
        "marker",
        "style",
        "a",
        "lineargradient",
        "stop",
        "symbol",
    ];
    let refuse = |what: &str| {
        Err(format!(
            "the diagram uses {what}, which a drawing can't carry"
        ))
    };
    let mut styles = 0;
    let options = roxmltree::ParsingOptions {
        allow_dtd: false,
        nodes_limit: 1_000_000,
        ..Default::default()
    };
    let Ok(doc) = roxmltree::Document::parse_with_options(svg, options) else {
        return refuse("markup that doesn't parse");
    };
    for node in doc.descendants() {
        if node.is_pi() {
            return refuse("a processing instruction");
        }
        // The renderer writes no comments. One inside `<style>` splits its text, so each
        // piece passes the checks below while the joined stylesheet doesn't.
        if node.is_comment() {
            return refuse("a comment");
        }
        if node.is_text() {
            let in_style = node
                .parent()
                .is_some_and(|p| p.tag_name().name().eq_ignore_ascii_case("style"));
            let text = node.text().unwrap_or_default().to_ascii_lowercase();
            // A backslash is a CSS escape (`u\72l(`), which a textual check can't see through.
            if in_style
                && (text.contains("@import")
                    || text.contains('\\')
                    || text.contains("/*")
                    || !local_urls_only(&text))
            {
                return refuse("a style that loads something outside it");
            }
            // The renderer's own stylesheet sets fonts and fills only. One that makes things
            // see-through or transformed came in through diagram text (label text the renderer
            // doesn't escape), and each see-through group is a whole layer to paint.
            if in_style
                && ISOLATING
                    .iter()
                    .chain(["transform"].iter())
                    .any(|p| sets_property(&text, p))
            {
                return refuse("a stylesheet that layers or transforms the drawing");
            }
            continue;
        }
        if !node.is_element() {
            continue;
        }
        let name = node.tag_name().name().to_ascii_lowercase();
        if !ELEMENTS.contains(&name.as_str()) {
            return refuse(&format!("a <{name}> element"));
        }
        // The renderer nests shallowly; deep nesting (each group a layer to paint) came from text.
        if node.ancestors().count() > MAX_DEPTH {
            return refuse("deeply nested groups");
        }
        if name == "style" && styles > 0 {
            return refuse("a second stylesheet");
        }
        styles += usize::from(name == "style");
        // A see-through group inside another one doubles the paint layers per level.
        if isolates(node) && node.ancestors().skip(1).any(isolates) {
            return refuse("nested see-through groups");
        }
        for attr in node.attributes() {
            let attr_name = attr.name().to_ascii_lowercase();
            let value = attr.value().trim().to_ascii_lowercase();
            if attr_name.starts_with("on") {
                return refuse("an event handler");
            }
            let link = attr_name == "href" || attr_name == "src";
            if link
                && !(value.starts_with('#')
                    || value.starts_with("https://")
                    || value.starts_with("http://"))
            {
                return refuse("a link to something outside it");
            }
            // `/*` is a CSS comment, which can hide a property name from the checks below.
            if value.contains('\\') || value.contains("/*") || !local_urls_only(&value) {
                return refuse("a style that loads something outside it");
            }
        }
    }
    Ok(())
}

/// Properties that make the image renderer paint a group as its own layer.
const ISOLATING: [&str; 6] = [
    "opacity",
    "filter",
    "mask",
    "clip-path",
    "mix-blend-mode",
    "isolation",
];

/// A group (or other container) painted as its own layer: one of [`ISOLATING`] as an
/// attribute, or in its `style`. Leaf shapes with `opacity` paint directly.
fn isolates(node: roxmltree::Node) -> bool {
    let container = matches!(
        node.tag_name().name().to_ascii_lowercase().as_str(),
        "g" | "svg" | "a" | "symbol"
    );
    container
        && node.attributes().any(|a| {
            let name = a.name().to_ascii_lowercase();
            let value = a.value().to_ascii_lowercase();
            ISOLATING.iter().any(|p| {
                name == *p
                    || (name == "style"
                        && value.split(';').any(|decl| {
                            decl.split(':')
                                .next()
                                .unwrap_or_default()
                                .trim()
                                .trim_start_matches('*')
                                == *p
                        }))
            })
        })
}

/// `css` sets `prop` somewhere: the name, then optional spaces, then `:`. A font named
/// "Filter Sans" doesn't count; `fill-opacity:` does (it ends in `opacity:`).
fn sets_property(css: &str, prop: &str) -> bool {
    css.match_indices(prop)
        .any(|(i, _)| css[i + prop.len()..].trim_start().starts_with(':'))
}

/// Every `url(` in `css` points inside the document (`url(#id)`, quotes allowed).
fn local_urls_only(css: &str) -> bool {
    css.match_indices("url(").all(|(i, _)| {
        css[i + 4..]
            .trim_start_matches([' ', '\t', '"', '\''])
            .starts_with('#')
    })
}

fn first_line(message: &str) -> String {
    let line = message
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("the diagram couldn't be drawn")
        .trim();
    line.chars().take(200).collect()
}

#[cfg(not(test))]
type Job = (
    String,
    Colors,
    async_channel::Sender<Result<String, String>>,
);

/// The one diagram worker, started on first use. Its larger stack covers the
/// renderer's recursive layout; an overflow there would abort the app, not panic.
#[cfg(not(test))]
fn worker() -> Option<&'static std::sync::mpsc::SyncSender<Job>> {
    static WORKER: std::sync::OnceLock<Option<std::sync::mpsc::SyncSender<Job>>> =
        std::sync::OnceLock::new();
    WORKER
        .get_or_init(|| {
            let (tx, rx) = std::sync::mpsc::sync_channel::<Job>(QUEUE);
            let run = move || {
                for (source, colors, reply) in rx {
                    // Nobody is waiting (the mod closed): skip the drawing.
                    if reply.is_closed() {
                        continue;
                    }
                    let _ = reply.send_blocking(svg(&source, &colors));
                }
            };
            std::thread::Builder::new()
                .name("mermaid".into())
                .stack_size(16 * 1024 * 1024)
                .spawn(run)
                .ok()
                .map(|_| tx)
        })
        .as_ref()
}

/// [`svg`] on the diagram worker, for the `mermaidSvg` host call.
pub fn svg_future(
    source: String,
    colors: Colors,
) -> impl std::future::Future<Output = Result<HostValue, HostError>> + Send {
    let (tx, rx) = async_channel::bounded(1);
    #[cfg(not(test))]
    {
        let queued = match worker() {
            Some(w) => w
                .try_send((source, colors, tx.clone()))
                .map_err(|e| match e {
                    std::sync::mpsc::TrySendError::Full(_) => {
                        "too many diagrams are waiting to be drawn"
                    }
                    std::sync::mpsc::TrySendError::Disconnected(_) => "the diagram worker stopped",
                }),
            None => Err("the diagram worker couldn't start"),
        };
        if let Err(e) = queued {
            let _ = tx.send_blocking(Err(e.to_owned()));
        }
    }
    // GPUI tests cannot be woken from a foreign thread (as `exec_future` in `src/mods.rs`).
    #[cfg(test)]
    let _ = tx.send_blocking(svg(&source, &colors));
    async move {
        let svg = rx
            .recv()
            .await
            .map_err(|_| HostError::new("the diagram was lost"))?
            .map_err(HostError::new)?;
        Ok(HostValue::from(svg))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flowchart_draws_with_the_given_colors() {
        let colors = Colors {
            dark: true,
            fill: Some("#343843".into()),
            border: Some("#dbbb6f".into()),
            ..Default::default()
        };
        let svg = svg(
            "flowchart TD\n  A[Refresh token] --> B{401?}\n  B -- no --> C[Continue]\n",
            &colors,
        )
        .unwrap();
        assert!(svg.contains("<svg"), "{svg}");
        assert!(
            svg.contains("Refresh token") && svg.contains("#dbbb6f"),
            "{svg}"
        );
    }

    #[test]
    fn a_broken_diagram_says_why_in_one_line() {
        let err = svg(
            "flowchart TD\n  subgraph one\n  A --> B\n",
            &Colors::default(),
        )
        .unwrap_err();
        assert!(!err.is_empty() && !err.contains('\n'), "{err}");
        let err = svg("not a diagram at all", &Colors::default()).unwrap_err();
        assert!(!err.contains('\n'), "{err}");
    }

    #[test]
    fn oversized_text_is_refused() {
        let big = format!("flowchart TD\n  A --> B{}\n", "x".repeat(MAX_SOURCE));
        assert!(svg(&big, &Colors::default()).unwrap_err().contains("KB"));
        let long = format!("flowchart TD\n{}", "  A --> B\n".repeat(MAX_LINES));
        assert!(
            svg(&long, &Colors::default())
                .unwrap_err()
                .contains("lines")
        );
        // Two lines, 625 links: refused before layout, not drawn for a minute.
        let a = (0..25)
            .map(|i| format!("a{i}"))
            .collect::<Vec<_>>()
            .join(" & ");
        let b = (0..25)
            .map(|i| format!("b{i}"))
            .collect::<Vec<_>>()
            .join(" & ");
        let dense = format!("flowchart TD\n  {a} --> {b}\n");
        assert!(
            svg(&dense, &Colors::default())
                .unwrap_err()
                .contains("joins over")
        );
        // Within the & limit, a long label shared by many links counts once per link.
        let label = "x".repeat(400);
        let shared =
            format!("flowchart TD\n  a0 & a1 & a2 & a3 -- {label} --> b0 & b1 & b2 & b3\n");
        assert!(
            svg(&shared, &Colors::default())
                .unwrap_err()
                .contains("labels")
        );
        let edges: String = (0..=MAX_EDGES)
            .map(|i| format!("  n{i} --> n{}\n", i + 1))
            .collect();
        assert!(
            svg(&format!("flowchart TD\n{edges}"), &Colors::default())
                .unwrap_err()
                .contains("links")
        );
    }

    #[test]
    fn styles_that_smuggle_markup_are_refused() {
        let colors = Colors::default();
        for source in [
            "flowchart TD\n  A --> B\n  linkStyle 0 stroke:red\"/><image href=\"file:///etc/hostname\" width=\"9\" height=\"9\"/><path d=\"\n",
            "flowchart TD\n  A --> B\n  style A fill:blue\" onload=\"x\n",
            "flowchart TD\n  A --> B\n  style A fill:blue\" x=\">\" onload=\"x\n",
            "flowchart TD\n  A --> B\n  style A fill:blue\" x=\">\" stroke=\"url(file:///x)\n",
            // A multibyte character before `=` once panicked a hand-rolled scanner.
            "flowchart TD\n  A --> B\n  style A fill:\u{e9}a=b\" onload=\"x\n",
            // A huge pattern aborted the app in the image renderer; one statement after `;` too.
            "flowchart LR\n  A --> B\n  style A fill:url(#p)\"/><pattern id=\"p\" width=\"1000000\" height=\"1000000\"><rect width=\"5\" height=\"5\"/></pattern><rect x=\"0\n",
            "flowchart LR\n  A --> B; classDef c fill:red\"/><g opacity=\".9\"><rect x=\"0\n",
            // The parser's own spellings: no space after the keyword, `;` inside brackets.
            "flowchart LR\n  A --> B\n  classDefX c fill:red\"/><g opacity=\".9\"><rect x=\"0\n  class A c\n",
            "flowchart LR\n  A --> B\n  linkStyleX 0 stroke:red\"/><g opacity=\".9\"><rect x=\"0\n",
            "flowchart LR\n  A --> B\n  style A fill:url(#p;\"/><style>g{opacity:.5}</style><rect x=\"0\n",
        ] {
            let err = svg(source, &colors).unwrap_err();
            assert!(
                err.contains("style value") || err.contains("can't carry"),
                "{err}"
            );
        }
        assert!(
            svg(
                "flowchart TD\n  A --> B\n  style A fill:#f9f,stroke:#333\n",
                &colors
            )
            .is_ok()
        );
    }

    #[test]
    fn limits_hold_at_their_edges() {
        let colors = Colors::default();
        let amps = |n: usize| {
            (0..=n)
                .map(|i| format!("a{i}"))
                .collect::<Vec<_>>()
                .join(" & ")
        };
        assert!(
            svg(
                &format!("flowchart TD\n  {} --> B\n", amps(MAX_FANOUT)),
                &colors
            )
            .is_ok()
        );
        let err = svg(
            &format!("flowchart TD\n  {} --> B\n", amps(MAX_FANOUT + 1)),
            &colors,
        )
        .unwrap_err();
        assert!(err.contains("joins over"), "{err}");
        assert!(svg("flowchart TD\n  A[R&D] --> B[Q&amp;A]\n", &colors).is_ok());
        for block in [
            "block-beta\n  columns 1099511627776\n  a b c\n",
            "block-beta\n  columns 3\n  a:100000000 b c\n",
        ] {
            let err = svg(block, &colors).unwrap_err();
            assert!(err.contains("columns"), "{err}");
        }
        assert!(svg("block-beta\n  columns 3\n  a:2 b c\n", &colors).is_ok());
        // With no `columns`, every block sits in one row: bounded by the block cap.
        let row = (0..MAX_NODES)
            .map(|i| format!("b{i}"))
            .collect::<Vec<_>>()
            .join(" ");
        assert!(svg(&format!("block-beta\n  {row}\n"), &colors).is_ok());
    }

    #[test]
    fn c4_diagrams_count_toward_the_limits() {
        let colors = Colors::default();
        let looped = "C4Context\n  Boundary(global, \"Loop\") {\n  }\n";
        assert!(
            svg(looped, &colors)
                .unwrap_err()
                .contains("boundaries share")
        );
        let twice = "C4Context\n  Boundary(b, \"B\") {\n    Boundary(b, \"B\") {\n    }\n  }\n";
        assert!(
            svg(twice, &colors)
                .unwrap_err()
                .contains("boundaries share")
        );
        let siblings = "C4Context\n  Boundary(b, \"B\") {\n  }\n  Boundary(b, \"B\") {\n  }\n";
        assert!(
            svg(siblings, &colors)
                .unwrap_err()
                .contains("boundaries share")
        );
        // Unique ids nest as a tree; the line and shape caps bound its depth.
        let deep = (0..MAX_LINES - 1)
            .map(|i| format!("Boundary(b{i}, \"B\") {{"))
            .collect::<Vec<_>>()
            .join("\n");
        if let Err(e) = svg(&format!("C4Context\n{deep}\n"), &colors) {
            panic!("{e}");
        }
        let ok = "C4Context\n  Boundary(b1, \"B\") {\n    System(s, \"Sys\")\n  }\n";
        assert!(svg(ok, &colors).is_ok());
        let rels = (0..=MAX_EDGES)
            .map(|_| "  Rel(a, b, \"uses\")".to_owned())
            .collect::<Vec<_>>()
            .join("\n");
        let many = format!("C4Context\n  System(a, \"A\")\n  System(b, \"B\")\n{rels}\n");
        assert!(svg(&many, &colors).unwrap_err().contains("links"));
        let long = format!(
            "C4Context\n  System(a, \"{}\")\n",
            "x".repeat(MAX_LABEL_BYTES + 1)
        );
        assert!(svg(&long, &colors).unwrap_err().contains("labels"));
    }

    /// Every kind the renderer draws passes the markup check as drawn: a renderer update that
    /// starts using another element shows up here, not as diagrams failing in the Doc pane.
    #[test]
    fn every_diagram_kind_passes_the_markup_check() {
        let colors = Colors {
            dark: true,
            fill: Some("#343843".into()),
            font: Some("Inter, sans-serif".into()),
            ..Default::default()
        };
        for source in [
            "flowchart LR\n  A[Start] -->|yes| B((Round))\n  B --> C{Q}\n  subgraph S\n  C --> D\n  end\n  click A \"https://example.com\"\n  style B fill:#f9f,stroke:#333,stroke-width:4px,stroke-dasharray: 5 5\n  classDef hot fill:#f00,font-family:'Inter'\n  class D hot\n  linkStyle 0 stroke:rgb(1, 2, 3)\n",
            "sequenceDiagram\n  participant A\n  participant B\n  A->>B: hi\n  Note over A,B: note\n  alt ok\n  B-->>A: yes\n  end\n",
            "classDiagram\n  class Animal{\n  +String name\n  +eat()\n  }\n  Animal <|-- Dog\n",
            "stateDiagram-v2\n  [*] --> Still\n  Still --> Moving\n  Moving --> [*]\n",
            "pie title Pets\n  \"Dogs\" : 386\n  \"Cats\" : 85\n",
            "erDiagram\n  CUSTOMER ||--o{ ORDER : places\n",
            "gantt\n  title A\n  dateFormat YYYY-MM-DD\n  section S\n  Task :a1, 2024-01-01, 30d\n",
            "gitGraph\n  commit\n  branch dev\n  commit\n  checkout main\n  merge dev\n",
            "journey\n  title Day\n  section Work\n  Code: 5: Me\n",
            "mindmap\n  root\n    A\n    B\n",
            "timeline\n  title T\n  2024 : a\n",
            "block-beta\n  columns 3\n  a:2 b c\n",
            "quadrantChart\n  title Q\n  x-axis Low --> High\n  y-axis Low --> High\n  A: [0.3, 0.6]\n",
            "xychart-beta\n  title X\n  x-axis [a, b, c]\n  y-axis 0 --> 10\n  bar [1, 5, 3]\n",
            "sankey-beta\n  A,B,10\n  B,C,5\n",
            "C4Context\n  System(s, \"Sys\")\n",
        ] {
            if let Err(e) = svg(source, &colors) {
                panic!("{}: {e}", source.lines().next().unwrap_or_default());
            }
        }
    }

    #[test]
    fn label_text_that_writes_layers_is_refused() {
        let colors = Colors::default();
        // Pie outside labels and quadrant axis labels reach the SVG unescaped.
        let quadrant = "quadrantChart\n  x-axis Low --> High\n  y-axis </tspan></text><style>*{opacity:.5;transform:scale(99)}</style><text><tspan> --> High\n  A: [0.3, 0.6]\n";
        let refused = "label has a `<` or `&`";
        assert!(svg(quadrant, &colors).unwrap_err().contains(refused));
        let pie = "pie\n  \"A\" : 50\n  \"B\" : 50\n  \"</text><style>*{stroke&#58;red;stroke-dasharray&#58;.01}</style><text>\" : 5\n";
        assert!(svg(pie, &colors).unwrap_err().contains(refused));
        // A small slice draws its label outside, unescaped: `&` is refused with a clear reason.
        let small = "pie\n  \"Big\" : 97\n  \"R&D\" : 3\n";
        assert!(svg(small, &colors).unwrap_err().contains(refused));
        assert!(svg("pie\n  \"Big\" : 97\n  \"Ops > Dev\" : 3\n", &colors).is_ok());
        let nested = "<svg><g opacity=\".5\"><g style=\"opacity:.5\"><rect/></g></g></svg>";
        assert!(check_markup(nested).unwrap_err().contains("see-through"));
        assert!(check_markup("<svg><g opacity=\".5\"><rect opacity=\".5\"/></g></svg>").is_ok());
        assert!(check_markup("<svg><style>a{}</style><style>b{}</style></svg>").is_err());
        assert!(check_markup("<svg><style>*{filter:blur(4px)}</style></svg>").is_err());
        assert!(check_markup("<svg><style>*{transform :scale(9)}</style></svg>").is_err());
        assert!(check_markup("<svg><style>*{font-family:Filter Sans}</style></svg>").is_ok());
        // A comment or `*` before the name can't hide a property.
        assert!(check_markup("<svg><style>*{opacity/**/:.5}</style></svg>").is_err());
        let hidden = "<svg><g style=\"opacity/**/:.5\"><g opacity=\".5\"><rect/></g></g></svg>";
        assert!(check_markup(hidden).is_err());
        let star = "<svg><g style=\"*opacity:.5\"><g opacity=\".5\"><rect/></g></g></svg>";
        assert!(check_markup(star).unwrap_err().contains("see-through"));
        for split in [
            "<svg><style>*{opac<!--x-->ity:.5}</style></svg>",
            "<svg><style>@imp<!--x-->ort 'x'</style></svg>",
        ] {
            assert!(
                check_markup(split).unwrap_err().contains("comment"),
                "{split}"
            );
        }
        // Only a see-through property counts; `fill-opacity` is not one.
        let fills = "<svg><g style=\"fill-opacity:.5\"><g opacity=\".5\"><rect/></g></g></svg>";
        assert!(check_markup(fills).is_ok());
        let between = "<svg><g opacity=\".5\"><g><g style=\"opacity:.5\"/></g></g></svg>";
        assert!(check_markup(between).unwrap_err().contains("see-through"));
        // Tiny dashes are refused before drawing; ordinary ones draw.
        assert!(
            svg(
                "flowchart TD\n  A --> B\n  style A stroke-dasharray:0.02 0.02\n",
                &colors
            )
            .unwrap_err()
            .contains("dash")
        );
        assert!(
            svg(
                "flowchart TD\n  A --> B\n  style A stroke-dasharray:5 5\n",
                &colors
            )
            .is_ok()
        );
    }

    #[test]
    fn dash_patterns_need_dashes_of_one_or_more() {
        for ok in ["5 5", "5px 5px", "5,5", "none", "NONE", "1"] {
            assert!(is_dasharray(ok), "{ok}");
        }
        for bad in ["0", "0.5", "-1", "5 0.1", "5\t5", "x"] {
            assert!(!is_dasharray(bad), "{bad}");
        }
        let colors = Colors::default();
        let link = "flowchart TD\n  A --> B\n  linkStyle 0 stroke-dasharray:0.1\n";
        assert!(svg(link, &colors).unwrap_err().contains("dash"));
        let default = "flowchart TD\n  A --> B\n  linkStyle default stroke-dasharray:0.1\n";
        assert!(svg(default, &colors).unwrap_err().contains("dash"));
        let sub = "flowchart TD\n  subgraph S\n    A\n  end\n  style S stroke-dasharray:0.1\n";
        assert!(svg(sub, &colors).unwrap_err().contains("dash"));
        let fine = "flowchart TD\n  A --> B\n  linkStyle 0 stroke-dasharray:4 2\n";
        assert!(svg(fine, &colors).is_ok());
    }

    #[test]
    fn deep_nesting_is_refused() {
        let deep = format!(
            "<svg>{}<rect/>{}</svg>",
            "<g>".repeat(MAX_DEPTH + 1),
            "</g>".repeat(MAX_DEPTH + 1)
        );
        assert!(check_markup(&deep).unwrap_err().contains("nested"));
        let shallow = format!("<svg>{}<rect/>{}</svg>", "<g>".repeat(8), "</g>".repeat(8));
        assert!(check_markup(&shallow).is_ok());
    }

    #[test]
    fn links_other_than_web_links_are_refused() {
        let colors = Colors::default();
        assert!(
            svg(
                "flowchart TD\n  A --> B\n  click A \"https://example.com\"\n",
                &colors
            )
            .is_ok()
        );
        let err = svg(
            "flowchart TD\n  A --> B\n  click A \"/docs/a.md\"\n",
            &colors,
        )
        .unwrap_err();
        assert!(err.contains("link"), "{err}");
    }

    #[test]
    fn markup_check_allows_drawing_and_refuses_the_rest() {
        assert!(check_markup(r##"<svg xmlns="http://www.w3.org/2000/svg"><style>svg{font-family:Inter}</style><g><a href="https://x.dev"><rect fill="url(#grad)" marker-end="url( '#arrow')"/></a><text>on=1 url(x) &lt;image&gt;</text></g></svg>"##).is_ok());
        for bad in [
            r#"<svg><image href="/dev/zero"/></svg>"#,
            r#"<svg><rect onclick="x"/></svg>"#,
            r#"<svg xmlns:xlink="http://www.w3.org/1999/xlink"><a xlink:href="javascript:x"/></svg>"#,
            r#"<svg><use href="/etc/hostname"/></svg>"#,
            r#"<svg><rect x=">" onload="x"/></svg>"#,
            r#"<svg><style>rect{fill:url( 'file:///x')}</style></svg>"#,
            r#"<svg><rect fill="&#117;rl(file:///x)"/></svg>"#,
            "<svg><rect fill=\"\u{e9}a=b\"/><rect onload=\"x\"/></svg>",
            "<svg><rect",
            r#"<svg><rect style="fill:url(file:///x)"/></svg>"#,
            r#"<svg><SCRIPT>x</SCRIPT></svg>"#,
            r#"<svg><style>@import "x";</style></svg>"#,
            r#"<svg><pattern id="p" width="9" height="9"/></svg>"#,
            r#"<svg><mask/></svg>"#,
            r#"<svg><filter id="f"><feFlood/></filter></svg>"#,
            r#"<svg><?xml-stylesheet href="file:///x"?><rect/></svg>"#,
            r#"<svg><rect fill="u\72l(file:///x)"/></svg>"#,
            r#"<svg><style>rect{fill:u\72l(file:///x)}</style></svg>"#,
        ] {
            assert!(check_markup(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn only_plain_colors_reach_the_svg() {
        assert!(
            is_color("#fff")
                && is_color("#1f2020")
                && is_color("#ffffff17")
                && is_color("transparent")
                && is_color("red")
        );
        for bad in [
            "",
            "#ggg",
            "red\"/><script>",
            "url(#x)",
            "rgb(1,2,3)",
            "#12345",
        ] {
            assert!(!is_color(bad), "{bad}");
        }
        assert!(is_font("Inter, 'SF Pro', sans-serif"));
        assert!(!is_font("x;}svg{fill:red") && !is_font("a\"b") && !is_font(""));
    }
}
