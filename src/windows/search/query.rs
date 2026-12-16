//! Query parsing and scoring. The catalog only needs a mandatory substring
//! and an optional directory constraint. All other checks happen on candidates.
use super::Kind;

pub(super) fn fold(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    let mut output = String::with_capacity(text.len());
    append_folded(&mut output, text.chars());
    output
}

pub(super) fn append_folded(output: &mut String, chars: impl Iterator<Item = char>) {
    output.extend(
        chars
            .flat_map(char::to_lowercase)
            .filter(|&c| c != '\u{307}')
            .map(|c| match c {
                'á' | 'à' | 'â' | 'ä' => 'a',
                'ç' => 'c',
                'é' | 'è' | 'ê' | 'ë' => 'e',
                'ğ' => 'g',
                'ı' | 'î' => 'i',
                'ö' => 'o',
                'ş' => 's',
                'ü' | 'û' => 'u',
                'ς' => 'σ',
                _ => c,
            }),
    );
}

pub(super) fn matches_parent(path: &str, filter: &str) -> bool {
    let path = fold(&path.replace('/', "\\"));
    path.trim_end_matches('\\')
        .strip_suffix(filter)
        .is_some_and(|base| base.is_empty() || base.ends_with('\\'))
}

fn extensions(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "picture" | "pictures" | "image" | "images" | "photo" | "photos" => {
            "png,jpg,jpeg,gif,webp,bmp,tif,tiff,heic,avif,svg,ico,raw"
        }
        "video" | "videos" | "movie" | "movies" => "mp4,mkv,mov,avi,webm,wmv,flv,m4v,mpeg,mpg,ts",
        "audio" | "music" | "song" | "songs" => "mp3,wav,wma,aac,m4a,ogg,flac,opus",
        "document" | "documents" | "doc" | "docs" => {
            "pdf,doc,docx,odt,ppt,pptx,xls,xlsx,csv,txt,rtf,md,ods,odp"
        }
        "text" | "txt" => "txt,md,rtf,log",
        "spreadsheet" | "spreadsheets" => "xls,xlsx,csv,ods",
        "archive" | "archives" | "zip" => "zip,rar,7z,gz,tar,bz2,xz,zst",
        "app" | "apps" | "program" | "programs" | "exe" => "exe,msi,bat,cmd,com,msix",
        "code" => "rs,c,cpp,h,hpp,cs,py,js,jsx,ts,tsx,java,go,html,css,php,rb,swift,kt,sql,svelte",
        "pdf" => "pdf",
        _ => return None,
    })
}

#[derive(Default)]
pub(super) struct Query {
    pub parent: Option<String>,
    pub text: String,
    pub folders_only: bool,
    pub glob: bool,
    include: Vec<String>,
    exclude: Vec<String>,
}

impl Query {
    pub fn parse(raw: &str) -> Self {
        let mut q = Self::default();
        let input = fold(raw.trim().trim_matches('"'));
        let mut words = Vec::new();
        for word in input.split_whitespace() {
            let filter = word.strip_prefix('-').unwrap_or(word);
            let list = filter.split_once(':').and_then(|(key, value)| {
                let v = value.trim_start_matches('=');
                match key {
                    "ext" if !v.trim_matches(['.', ',', ';', '*']).is_empty() => Some(v),
                    "kind" | "type" => extensions(v),
                    _ => None,
                }
            });
            if let Some(list) = list {
                let target = if word.starts_with('-') {
                    &mut q.exclude
                } else {
                    &mut q.include
                };
                for ext in list
                    .split([',', ';'])
                    .map(|s| s.trim_start_matches(['.', '*']))
                {
                    if !ext.is_empty() && !target.iter().any(|s| s == ext) {
                        target.push(ext.to_owned());
                    }
                }
            } else {
                words.push(word);
            }
        }
        let path = if q.filtered() { words.join(" ") } else { input };
        let path = if path.contains('/') {
            path.replace('/', "\\")
        } else {
            path
        };
        q.folders_only = path.ends_with('\\');
        let leaf = path.trim_end_matches('\\');
        q.text = if let Some((dir, name)) = leaf.rsplit_once('\\') {
            q.parent = Some(dir.to_owned());
            name.to_owned()
        } else {
            leaf.to_owned()
        };
        q.glob = q.text.contains(['*', '?']);
        q
    }

    pub fn filtered(&self) -> bool {
        !self.include.is_empty() || !self.exclude.is_empty()
    }

    pub fn probe<'a>(&'a self, terms: &[&'a str]) -> &'a str {
        if self.glob {
            self.text
                .split(['*', '?'])
                .max_by_key(|s| s.len())
                .unwrap_or("")
        } else if let Some(first) = terms.first() {
            first
        } else if self.include.len() == 1 {
            &self.include[0]
        } else if !self.include.is_empty() {
            "."
        } else {
            ""
        }
    }

    pub fn accepts(&self, name: &str, kind: Kind) -> bool {
        if self.folders_only && kind != Kind::Folder {
            return false;
        }
        if self.filtered() {
            let ext = name
                .rsplit_once('.')
                .filter(|(stem, _)| !stem.is_empty() && kind != Kind::Folder)
                .map(|(_, ext)| ext);
            if (!self.include.is_empty() && !self.include.iter().any(|s| Some(s.as_str()) == ext))
                || self.exclude.iter().any(|s| Some(s.as_str()) == ext)
            {
                return false;
            }
        }
        true
    }

    // Lower costs sort first. Keep exact names and stems ahead of prefixes,
    // then prefer word boundaries, early substrings and compact names.
    pub fn rank(&self, name: &str, terms: &[&str], indexed: bool, kind: Kind) -> Option<usize> {
        if !self.accepts(name, kind) {
            return None;
        }
        if self.glob {
            return wildcard(&self.text, name).then_some(0);
        }
        let query = self.text.as_str();
        if query.is_empty() || name == query {
            return Some(0);
        }
        let length = if name.is_ascii() {
            name.len().min(40)
        } else {
            name.chars().take(40).count()
        };
        if let Some(rest) = name.strip_prefix(query) {
            if kind == Kind::File && rest.strip_prefix('.').is_some_and(|ext| !ext.contains('.')) {
                return Some(100 + length);
            }
            return Some(200 + length);
        }
        if indexed && terms.len() > 1 && !terms[1..].iter().all(|t| name.contains(t)) {
            return None;
        }
        let mut occurrences = name.match_indices(query);
        if let Some((first, _)) = occurrences.next() {
            let boundary = |i| !name[..i].ends_with(char::is_alphanumeric);
            if boundary(first) || occurrences.any(|(i, _)| boundary(i)) {
                return Some(400 + length);
            }
            return Some(600 + first.min(100) + length / 2);
        }
        if !indexed && kind == Kind::App && query.chars().nth(1).is_some() {
            let mut initials = name
                .split(|c: char| !c.is_alphanumeric())
                .filter_map(|s| s.chars().next());
            if query.chars().all(|c| initials.any(|letter| letter == c)) {
                return Some(760 + length);
            }
        }
        (terms.len() > 1 && (indexed || terms.iter().all(|part| name.contains(part))))
            .then_some(850 + length)
    }
}

// Match the entire filename. Retry the suffix after the most recent star
// one Unicode scalar later. No recursion or per-candidate allocation.
fn wildcard(mut pattern: &str, mut name: &str) -> bool {
    if let Some(suffix) = pattern.strip_prefix('*')
        && !suffix.contains(['*', '?'])
    {
        return name.ends_with(suffix);
    }
    let mut retry = None;
    while !name.is_empty() {
        if let Some(tail) = pattern.strip_prefix('*') {
            pattern = tail;
            if tail.is_empty() {
                return true;
            }
            retry = Some((tail, name));
        } else if let Some(c) = pattern.chars().next()
            && (c == '?' || name.starts_with(c))
        {
            pattern = &pattern[c.len_utf8()..];
            name = &name[name.chars().next().unwrap().len_utf8()..];
        } else if let Some((suffix, remaining)) = retry
            && let Some(c) = remaining.chars().next()
        {
            pattern = suffix;
            name = &remaining[c.len_utf8()..];
            retry = Some((suffix, name));
        } else {
            return false;
        }
    }
    pattern.trim_matches('*').is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcards_are_anchored_and_count_unicode_scalars() {
        assert!(wildcard("a*?中*.pdf", "a🙂中x.pdf"));
        assert!(wildcard("a**b*c", "abbbc"));
        assert!(wildcard("*a?b", "baaaab"));
        assert!(wildcard("*.pdf", ".pdf"));
        assert!(!wildcard("?.txt", "ab.txt"));
        assert!(!wildcard("one*", "someone"));
        assert!(!wildcard("*.pdf", "report.pdf.exe"));
        assert!(!wildcard("*?", ""));
    }

    #[test]
    fn filter_syntax_preserves_unfinished_text_and_dotfiles() {
        let q = Query::parse("EXT:=.PDF;*.JPG ext:png -ext:jpg old notes");
        assert_eq!(q.text, "old notes");
        assert_eq!(q.include, ["pdf", "jpg", "png"]);
        assert_eq!(q.exclude, ["jpg"]);
        assert_eq!(Query::parse("ext:").text, "ext:");
        assert_eq!(Query::parse("type:xyz").text, "type:xyz");
        let pdf = Query::parse("ext:pdf");
        assert!(pdf.rank(".pdf", &[], false, Kind::File).is_none());
        assert!(pdf.rank("folder.pdf", &[], true, Kind::Folder).is_none());
    }
}
