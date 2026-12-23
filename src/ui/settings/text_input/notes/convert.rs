use super::{BTreeMap, Deserialize, Face, Paragraph, Range, Serialize, Styles};
use pulldown_cmark::{Event, Options, Parser, Tag};

// Only needed if the other representation would lose information (e.g.
// literal Markdown in rich text, noncanonical delimiters or overlapping runs).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Alternate {
    text: String,
    faces: BTreeMap<usize, Face>,
    paragraphs: BTreeMap<usize, Paragraph>,
}
impl Alternate {
    pub(super) fn bytes(&self) -> usize {
        self.text.len() + 64 * (self.faces.len() + self.paragraphs.len())
    }
}

impl Styles {
    pub(super) fn convert(&mut self, text: &mut String, anchor: &mut usize, cursor: &mut usize) {
        let mut out = convert(text, self, [*anchor, *cursor]);
        if let Some(saved) = self.alternate.take() {
            out.text = saved.text;
            out.styles.faces = saved.faces;
            out.styles
                .faces
                .retain(|p, _| out.text.is_char_boundary(*p));
            out.styles.paragraphs = saved.paragraphs;
        }
        let (a, b) = out.positions;
        let clamp = |p: usize| out.text.floor_char_boundary(p.min(out.text.len()));
        *anchor = clamp(a);
        *cursor = clamp(b);
        // Check once at switch time, never on each keystroke or render.
        let back = convert(&out.text, &out.styles, [0, 0]);
        if back.text != *text || back.styles != *self {
            out.styles.alternate = Some(Box::new(Alternate {
                text: std::mem::take(text),
                faces: std::mem::take(&mut self.faces),
                paragraphs: std::mem::take(&mut self.paragraphs),
            }));
        }
        *self = out.styles;
        *text = out.text;
    }
}

#[derive(Default)]
struct Output {
    text: String,
    styles: Styles,
    positions: (usize, usize),
    source: [usize; 2],
}
impl Output {
    fn push(&mut self, s: &str, face: Face) {
        if s.is_empty() {
            return;
        }
        if self
            .styles
            .faces
            .last_key_value()
            .map(|(_, f)| *f)
            .unwrap_or_default()
            != face
        {
            self.styles.faces.insert(self.text.len(), face);
        }
        self.text.push_str(s);
    }
    fn map(&mut self, r: Range<usize>, len: usize) {
        let start = self.text.len() - len;
        for (i, pos) in [&mut self.positions.0, &mut self.positions.1]
            .into_iter()
            .enumerate()
        {
            let p = self.source[i];
            if (r.start..=r.end).contains(&p) {
                *pos = start + (p - r.start).min(len);
            }
        }
    }
}
fn convert(text: &str, style: &Styles, source: [usize; 2]) -> Output {
    let mut out = Output {
        source,
        ..Default::default()
    };
    out.styles.rich = !style.rich;
    if style.rich {
        markdown(text, style, &mut out);
    } else {
        rich(text, style, &mut out);
    }
    if out
        .styles
        .faces
        .last_key_value()
        .is_some_and(|(_, f)| *f != Face::default())
    {
        out.styles.faces.insert(out.text.len(), Face::default());
    }
    out
}

#[derive(Clone, Copy, Default)]
struct Change {
    skip: usize,
    insert: &'static str,
    delta: [isize; 3],
    heading: u8,
}

// Read source offsets instead of rebuilding from text events. This keeps
// whitespace, links, code, HTML and other unsupported syntax intact.
fn rich(text: &str, style: &Styles, out: &mut Output) {
    let mut changes = BTreeMap::<usize, Change>::new();
    changes.entry(0).or_default();
    for &p in style.faces.keys() {
        changes.entry(p).or_default();
    }
    let options = Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    for (event, r) in Parser::new_ext(text, options).into_offset_iter() {
        let Event::Start(tag) = event else { continue };
        let s = &text[r.clone()];
        let (slot, n) = match tag {
            Tag::Strong => (0, 2),
            Tag::Emphasis => (1, 1),
            Tag::Strikethrough => (
                2,
                if s.starts_with("~~") && s.ends_with("~~") {
                    2
                } else {
                    1
                },
            ),
            Tag::Heading { level, .. } => {
                let hashes = s.bytes().take_while(|&b| b == b'#').count();
                if hashes > 0 {
                    let c = changes.entry(r.start).or_default();
                    c.heading = level as u8;
                    c.skip = hashes + usize::from(s[hashes..].starts_with(' '));
                }
                continue;
            }
            Tag::Item => {
                let marker = s.split([' ', '\n']).next().unwrap_or("");
                if matches!(marker, "-" | "*" | "+") && s[marker.len()..].starts_with(' ') {
                    let c = changes.entry(r.start).or_default();
                    (c.skip, c.insert) = match s.get(2..6) {
                        Some("[ ] ") => (6, "☐ "),
                        Some("[x] " | "[X] ") => (6, "☑ "),
                        _ => (2, "• "),
                    };
                } else if marker.ends_with(')')
                    && marker[..marker.len() - 1]
                        .bytes()
                        .all(|b| b.is_ascii_digit())
                {
                    let c = changes.entry(r.start + marker.len() - 1).or_default();
                    c.skip = 1;
                    c.insert = ".";
                }
                continue;
            }
            _ => continue,
        };
        if r.len() < 2 * n {
            continue;
        }
        let open = changes.entry(r.start).or_default();
        open.skip = n;
        open.delta[slot] += 1;
        let close = changes.entry(r.end - n).or_default();
        close.skip = n;
        close.delta[slot] -= 1;
    }
    out.styles.paragraphs = style.paragraphs.clone();
    let mut flags = [0isize; 3];
    let mut line = 0;
    let mut last = 0;
    let mut consumed = 0;
    let mut changes = changes.into_iter().peekable();
    while let Some((pos, c)) = changes.next() {
        line += text[last..pos].matches('\n').count();
        last = pos;
        if c.heading > 0 {
            let size = style.paragraphs.get(&line).map_or(
                match c.heading {
                    1 => 21,
                    2 => 18,
                    _ => 15,
                },
                |p| p.size,
            );
            out.styles.paragraphs.insert(
                line,
                Paragraph {
                    heading: true,
                    size,
                    level: c.heading,
                },
            );
        }
        for (count, delta) in flags.iter_mut().zip(c.delta) {
            *count += delta;
        }
        let end = changes.peek().map_or(text.len(), |(p, _)| *p);
        consumed = consumed.max(pos + c.skip);
        let start = consumed.max(pos).min(end);
        if c.skip > 0 {
            out.push(c.insert, Face::default());
            out.map(pos..start, c.insert.len());
        }
        let mut face = style.face(pos);
        if flags[0] > 0 {
            face.weight = face.weight.max(700);
        }
        face.italic |= flags[1] > 0;
        face.strike |= flags[2] > 0;
        out.push(&text[start..end], face);
        out.map(start..end, end - start);
    }
}

fn markdown(text: &str, style: &Styles, out: &mut Output) {
    let mut start = 0;
    let mut blocks = Parser::new(text)
        .into_offset_iter()
        .filter_map(|(e, r)| matches!(e, Event::Start(Tag::CodeBlock(_))).then_some(r))
        .peekable();
    for (line, s) in text.split('\n').enumerate() {
        let end = start + s.len();
        while blocks.peek().is_some_and(|r| r.end <= start) {
            blocks.next();
        }
        let code = blocks.peek().is_some_and(|r| r.contains(&start));
        let mut pos = start;
        let body = s.trim_start_matches(' ');
        let indent = s.len() - body.len();
        if !code {
            out.push(&s[..indent], Face::default());
            out.map(start..start + indent, indent);
            pos += indent;
            if let Some(p) = style.paragraphs.get(&line) {
                let level = p.level.clamp(1, 6);
                if p.heading {
                    out.push(&"#".repeat(level as usize), Face::default());
                    out.push(" ", Face::default());
                }
                let standard = if p.heading {
                    match level {
                        1 => 21,
                        2 => 18,
                        _ => 15,
                    }
                } else {
                    13
                };
                if p.size != standard {
                    out.styles.paragraphs.insert(
                        line,
                        Paragraph {
                            size: p.size,
                            heading: false,
                            level: 0,
                        },
                    );
                }
            }
            if let Some((len, super::Tool::Numbers)) = super::prefix(body) {
                out.push(&body[..len], Face::default());
                out.map(pos..pos + len, len);
                pos += len;
            }
            for (from, to) in [("• ", "- "), ("☐ ", "- [ ] "), ("☑ ", "- [x] ")] {
                if body.starts_with(from) {
                    out.push(to, Face::default());
                    out.map(pos..pos + from.len(), to.len());
                    pos += from.len();
                    break;
                }
            }
        }
        let mut open: Vec<&str> = Vec::with_capacity(3);
        for next in style.faces.range(pos..end).map(|(&i, _)| i).chain([end]) {
            if next == pos {
                continue;
            }
            let f = style.face(pos);
            let run = &text[pos..next];
            let mut target = Vec::with_capacity(3);
            if !code && !run.trim().is_empty() {
                if f.weight >= 700 {
                    target.push("**");
                }
                if f.italic {
                    target.push("*");
                }
                if f.strike {
                    target.push("~~");
                }
            }
            let keep = open.iter().zip(&target).take_while(|(a, b)| a == b).count();
            for m in open.drain(keep..).rev() {
                out.push(m, Face::default());
            }
            let left = run.len() - run.trim_start().len();
            let right = run.trim_end().len().max(left);
            out.push(&run[..left], Face::default());
            out.map(pos..pos + left, left);
            for &m in &target[keep..] {
                out.push(m, Face::default());
            }
            open = target;
            let mut extra = Face::default();
            if !matches!(f.weight, 400 | 700) {
                extra.weight = f.weight;
            }
            out.push(&run[left..right], extra);
            out.map(pos + left..pos + right, right - left);
            if right < run.len() {
                let following = style.face(next);
                let shared = if next == end {
                    0
                } else {
                    open.iter()
                        .take_while(|m| match **m {
                            "**" => following.weight >= 700,
                            "*" => following.italic,
                            _ => following.strike,
                        })
                        .count()
                };
                for m in open.drain(shared..).rev() {
                    out.push(m, Face::default());
                }
                out.push(&run[right..], Face::default());
                out.map(pos + right..next, run.len() - right);
            }
            pos = next;
        }
        for m in open.into_iter().rev() {
            out.push(m, Face::default());
        }
        if pos == start + indent && pos == end {
            out.map(end..end, 0);
        }
        if end < text.len() {
            out.push("\n", Face::default());
        }
        start = end + 1;
    }
}

#[cfg(test)]
mod tests {
    use super::{Face, Paragraph, Styles};
    fn switch(text: &mut String, style: &mut Styles) {
        let mut end = text.len();
        style.convert(text, &mut 0, &mut end);
        assert!(text.is_char_boundary(end));
    }
    #[test]
    fn formatting_the_entire_numbered_item_keeps_its_marker() {
        let mut s = Styles {
            rich: true,
            ..Default::default()
        };
        s.faces.insert(
            0,
            Face {
                weight: 700,
                ..Default::default()
            },
        );
        let mut text = String::from("12. Go");
        switch(&mut text, &mut s);
        assert_eq!(text, "12. **Go**");
        s.replace(&text, 4..6, "", None);
        text.replace_range(4..6, "");
        s.replace(&text, 6..8, "", None);
        text.replace_range(6..8, "");
        switch(&mut text, &mut s);
        assert_eq!(text, "12. Go");
        assert_eq!(s.face(4).weight, 400);
    }

    #[test]
    fn markdown_import_and_edited_export() {
        let mut text =
            "## Day\n\n- [x] **Café**\n- [ ] _walk_\n- ~~skip~~\n1. **a *b* c**".to_string();
        let mut s = Styles::default();
        switch(&mut text, &mut s);
        assert_eq!(text, "Day\n\n☑ Café\n☐ walk\n• skip\n1. a b c");
        assert!(s.heading(0));
        assert_eq!(s.size(0), 18);
        assert_eq!(s.face(text.find("Café").unwrap()).weight, 700);
        assert!(s.face(text.find("walk").unwrap()).italic);
        assert!(s.face(text.find("skip").unwrap()).strike);
        let b = s.face(text.find('b').unwrap());
        assert!(b.italic && b.weight == 700);
        s.alternate = None;
        switch(&mut text, &mut s);
        assert!(text.starts_with("## Day\n\n- [x] **Café**\n- [ ] *walk*\n- ~~skip~~"));
        assert!(text.ends_with("**a *b* c**"), "{text}");
    }
    #[test]
    fn rich_export_survives_save_and_markdown_edits() {
        let mut text = "Title\n☐ Café\n• Plan".to_string();
        let mut s = Styles {
            rich: true,
            ..Default::default()
        };
        s.paragraphs.insert(
            0,
            Paragraph {
                heading: true,
                level: 1,
                size: 26,
            },
        );
        let i = text.find('C').unwrap();
        let face = Face {
            weight: 800,
            italic: true,
            strike: false,
        };
        s.faces.insert(i, face);
        s.faces.insert(i + 5, Face::default());
        switch(&mut text, &mut s);
        assert_eq!(text, "# Title\n- [ ] ***Café***\n- Plan");
        let mut s: Styles = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        s.replace(&text, text.len()..text.len(), "!", None);
        text.push('!');
        switch(&mut text, &mut s);
        assert_eq!(text, "Title\n☐ Café\n• Plan!");
        assert_eq!(s.size(0), 26);
        assert_eq!(s.face(i), face);
    }
    #[test]
    fn preserve_code_links_and_noncanonical_source() {
        let original = "### Hi\n+ [X] [**β**](https://example.org)\n\n`**literal**`\n\n~~~\n- [x] **code**\n~~~";
        let mut text = original.to_owned();
        let mut s = Styles::default();
        switch(&mut text, &mut s);
        assert!(text.contains("☑ [β](https://example.org)"));
        assert!(text.contains("`**literal**`"));
        assert!(text.contains("- [x] **code**"));
        switch(&mut text, &mut s);
        assert_eq!(text, original);
    }
    #[test]
    fn repeated_switch_preserves_selection_and_literal_rich_text() {
        let mut text = "**β**".to_owned();
        let mut s = Styles::default();
        let (mut a, mut b) = (2, 4);
        s.convert(&mut text, &mut a, &mut b);
        assert_eq!(&text[a..b], "β");
        s.convert(&mut text, &mut a, &mut b);
        assert_eq!(&text[a..b], "β");
        let mut s = Styles {
            rich: true,
            ..Default::default()
        };
        for _ in 0..4 {
            switch(&mut text, &mut s);
        }
        assert_eq!(text, "**β**");
        assert!(s.faces.is_empty());
    }
}
