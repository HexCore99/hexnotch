//! Immutable search blocks with a bounded resident tier. Spill excess blocks
//! to an anonymous file and reclaim obsolete directory snapshots on compaction.
use super::{Directory, Hit, Kind};
use std::{
    collections::HashMap,
    ffi::{OsStr, OsString},
    fs::File,
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, Read, Seek, SeekFrom, Write},
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
};

const BLOCK: usize = 512 * 1024;

// Search stays indexed while the notch is closed. Keep a few blocks for small
// catalogs and probe selection, then use the existing anonymous backing file.
const CACHE_BYTES: usize = 4 * BLOCK;

// Changes can touch the last row of every block during a long session. Track
// obsolete rows with one bit each, allocating nothing for untouched blocks.
#[derive(Default)]
struct Obsolete(Vec<u64>);

impl Obsolete {
    fn mark(&mut self, start: usize, end: usize) {
        if start >= end {
            return;
        }
        let words = end.div_ceil(64);
        if self.0.len() < words {
            self.0.resize(words, 0);
        }
        for (word, bits) in self.0.iter_mut().enumerate().take(words).skip(start / 64) {
            let first = start.saturating_sub(word * 64);
            let last = (end - word * 64).min(64);
            *bits |= (u64::MAX << first) & (u64::MAX >> (64 - last));
        }
    }

    fn contains(&self, row: usize) -> bool {
        self.0
            .get(row / 64)
            .is_some_and(|word| word & (1u64 << (row % 64)) != 0)
    }
}

const FOLDER: u32 = 1 << 31;
// UTF-8 search offset, parent offset, optional original spelling + folder bit.
// A zero spelling reuses the search text. Parent paths always precede names.
type Row = [u32; 3];
#[derive(Default)]
struct Block {
    names: String,
    rows: Vec<Row>,
    wide: Vec<u16>,
}
impl Block {
    fn push(&mut self, value: &OsStr) -> u32 {
        let offset = self.wide.len();
        self.wide.push(0);
        self.wide.extend(value.encode_wide());
        self.wide[offset] = (self.wide.len() - offset - 1) as u16;
        offset as u32
    }
    fn get(&self, offset: u32) -> &[u16] {
        let i = offset as usize;
        &self.wide[i + 1..i + 1 + self.wide[i] as usize]
    }
    fn bytes(&self) -> usize {
        self.names.len() + size_of_val(self.rows.as_slice()) + self.wide.len() * 2
    }
    fn lower(&self, row: usize) -> &str {
        let start = self.rows[row][0] as usize;
        let end = self
            .rows
            .get(row + 1)
            .map_or(self.names.len(), |r| r[0] as usize);
        &self.names[start..end - 1]
    }

    fn original<'a>(&'a self, flags: u32, lower: &'a str) -> Name<'a> {
        match flags & !FOLDER {
            0 => Name::Text(lower),
            offset => Name::Wide(self.get(offset)),
        }
    }

    fn read_details(&mut self, mut file: &File, info: &Stored) -> io::Result<()> {
        self.rows.resize(info.rows, [0; 3]);
        self.wide.resize(info.wide, 0);
        file.read_exact(bytemuck::cast_slice_mut(&mut self.rows))?;
        file.read_exact(bytemuck::cast_slice_mut(&mut self.wide))
    }
}

struct Stored {
    cached: Option<Block>,
    pos: u64,
    names: usize,
    rows: usize,
    wide: usize,
    dead: Obsolete,
}
#[derive(Clone, Copy)]
struct Location {
    block: u32,
    start: u32,
    end: u32,
}

fn key(path: &Path) -> u64 {
    let mut hash = DefaultHasher::new();
    // Hash path components so equivalent Windows separators share a directory.
    path.hash(&mut hash);
    hash.finish()
}

#[derive(Default)]
pub(super) struct Catalog {
    file: Option<File>,
    // The worker owns the catalog and runs one query at a time.
    scratch: std::cell::RefCell<Block>,
    resident: usize,
    blocks: Vec<Stored>,
    pending: Block,
    dead: Obsolete,
    // Freeze the initial lookup into a dense array. Only subsequent changes
    // need hash table spare capacity. start == end marks an invalidated slot.
    base: Box<[(u64, Location)]>,
    dirs: HashMap<u64, Location>,
    stale: usize,
    total: usize,
}

pub(super) enum Name<'a> {
    Text(&'a str),
    Wide(&'a [u16]),
}
impl Name<'_> {
    fn owned(self) -> OsString {
        match self {
            Self::Text(s) => s.into(),
            Self::Wide(w) => OsString::from_wide(w),
        }
    }
}
pub(super) enum Source<'a> {
    Existing(&'a Hit),
    Indexed(&'a [u16], Name<'a>, usize),
}
impl Source<'_> {
    // Folding is for matching only. Never classify a look-alike extension
    // (for example .exé) as a runnable application.
    pub(super) fn executable_spelling(&self) -> bool {
        match self {
            Self::Indexed(_, Name::Wide(name), _) => name.last_chunk::<4>().is_some_and(|ext| {
                ext.iter().zip(b".exe").all(|(&unit, byte)| {
                    u8::try_from(unit).is_ok_and(|c| c.eq_ignore_ascii_case(byte))
                })
            }),
            _ => true,
        }
    }

    pub(super) fn depth(&self) -> usize {
        match self {
            Self::Existing(hit) if hit.kind == Kind::App => 0,
            Self::Existing(hit) => hit.path.components().count(),
            Self::Indexed(_, _, depth) => *depth,
        }
    }

    pub(super) fn hit(self, kind: Kind) -> Hit {
        match self {
            Source::Existing(hit) => hit.clone(),
            Source::Indexed(parent, name, _) => {
                let name = name.owned();
                Hit {
                    kind,
                    path: PathBuf::from(OsString::from_wide(parent)).join(&name),
                    name: name.to_string_lossy().into_owned(),
                }
            }
        }
    }
}

fn directory_depth(dir: &[u16]) -> usize {
    dir.iter()
        .filter(|&&c| c == b'\\' as u16 || c == b'/' as u16)
        .count()
        + 2
}

fn kind(flags: u32) -> Kind {
    if flags & FOLDER != 0 {
        Kind::Folder
    } else {
        Kind::File
    }
}

impl Catalog {
    fn seal(&mut self, budget: usize) -> io::Result<()> {
        let block = &mut self.pending;
        let mut stored = Stored {
            cached: None,
            pos: 0,
            names: block.names.len(),
            rows: block.rows.len(),
            wide: block.wide.len(),
            dead: Obsolete::default(),
        };
        if self.resident + block.bytes() <= budget {
            block.names.shrink_to_fit();
            block.rows.shrink_to_fit();
            block.wide.shrink_to_fit();
            self.resident += block.bytes();
            stored.cached = Some(std::mem::take(block));
        } else {
            if self.file.is_none() {
                self.file = Some(tempfile::tempfile()?);
            }
            let file = self.file.as_mut().unwrap();
            stored.pos = file.seek(SeekFrom::End(0))?;
            file.write_all(block.names.as_bytes())?;
            file.write_all(bytemuck::cast_slice(&block.rows))?;
            file.write_all(bytemuck::cast_slice(&block.wide))?;
            block.names.clear();
            block.rows.clear();
            block.wide.clear();
        }
        stored.dead = std::mem::take(&mut self.dead);
        self.blocks.push(stored);
        Ok(())
    }

    pub(super) fn insert(&mut self, path: PathBuf, dir: Directory) -> io::Result<()> {
        if self.pending.bytes() >= BLOCK {
            self.seal(CACHE_BYTES)?;
        }
        let id = key(&path);
        self.invalidate(id);
        if dir.items.is_empty() {
            return Ok(());
        }
        let block = &mut self.pending;
        let start = block.rows.len() as u32;
        let parent = block.push(path.as_os_str());
        let base = block.names.len() as u32;
        block.names.push_str(&dir.names);
        for (offset, name, kind) in dir.items {
            let spelling = name.map_or(0, |name| block.push(&name));
            let flags = if kind == Kind::Folder { FOLDER } else { 0 };
            block
                .rows
                .push([base + offset as u32, parent, spelling | flags]);
        }
        let end = block.rows.len() as u32;
        self.total += (end - start) as usize;
        self.dirs.insert(
            id,
            Location {
                block: self.blocks.len() as u32,
                start,
                end,
            },
        );
        Ok(())
    }

    pub(super) fn finish_scan(&mut self) {
        // Compaction may already have frozen earlier blocks during the scan.
        if !self.base.is_empty() {
            return;
        }
        let mut base = std::mem::take(&mut self.dirs)
            .into_iter()
            .collect::<Vec<_>>();
        base.sort_unstable_by_key(|entry| entry.0);
        self.base = base.into_boxed_slice();
    }

    fn base_slot(&self, id: u64) -> Option<usize> {
        self.base.binary_search_by_key(&id, |entry| entry.0).ok()
    }

    fn lookup(&self, id: u64) -> Option<Location> {
        self.dirs.get(&id).copied().or_else(|| {
            let loc = self.base[self.base_slot(id)?].1;
            (loc.start != loc.end).then_some(loc)
        })
    }

    fn invalidate(&mut self, id: u64) {
        let Some(loc) = self.dirs.remove(&id).or_else(|| {
            let i = self.base_slot(id)?;
            let loc = self.base[i].1;
            self.base[i].1.start = loc.end;
            (loc.start != loc.end).then_some(loc)
        }) else {
            return;
        };
        let dead = match self.blocks.get_mut(loc.block as usize) {
            Some(block) => &mut block.dead,
            None => &mut self.dead,
        };
        dead.mark(loc.start as usize, loc.end as usize);
        self.stale += (loc.end - loc.start) as usize;
    }

    // A negative substring probe needs only the packed names, even on disk.
    fn load<'a>(
        &'a self,
        i: usize,
        scratch: &'a mut Block,
        probe: Option<&memchr::memmem::Finder<'_>>,
    ) -> io::Result<Option<(&'a Block, &'a Obsolete, usize)>> {
        let (block, dead) = match self.blocks.get(i) {
            None => (&self.pending, &self.dead),
            Some(info) => {
                if let Some(block) = &info.cached {
                    (block, &info.dead)
                } else {
                    let mut file = self.file.as_ref().unwrap();
                    file.seek(SeekFrom::Start(info.pos))?;
                    let mut bytes = std::mem::take(&mut scratch.names).into_bytes();
                    bytes.resize(info.names, 0);
                    file.read_exact(&mut bytes)?;
                    scratch.names = String::from_utf8(bytes).map_err(io::Error::other)?;
                    let Some(pos) = probe.map_or(Some(0), |f| f.find(scratch.names.as_bytes()))
                    else {
                        return Ok(None);
                    };
                    scratch.read_details(file, info)?;
                    return Ok(Some((scratch, &info.dead, pos)));
                }
            }
        };
        Ok(probe
            .map_or(Some(0), |f| f.find(block.names.as_bytes()))
            .map(|pos| (block, dead, pos)))
    }

    fn directory(&self, path: &Path, mut visit: impl FnMut(Name<'_>, Kind)) -> io::Result<()> {
        let Some(loc) = self.lookup(key(path)) else {
            return Ok(());
        };
        let mut scratch = Block::default();
        let (block, _, _) = self.load(loc.block as usize, &mut scratch, None)?.unwrap();
        for i in loc.start as usize..loc.end as usize {
            let flags = block.rows[i][2];
            visit(block.original(flags, block.lower(i)), kind(flags));
        }
        Ok(())
    }

    pub(super) fn favorite(&self, path: &Path) -> Option<Hit> {
        let name = path.file_name()?;
        let mut hit = None;
        self.directory(path.parent()?, |wide, kind| {
            if match wide {
                Name::Text(text) => OsStr::new(text) == name,
                Name::Wide(w) => w.iter().copied().eq(name.encode_wide()),
            } {
                hit = Some(Hit {
                    kind,
                    path: path.into(),
                    name: name.to_string_lossy().into_owned(),
                });
            }
        })
        .ok()?;
        hit
    }

    pub(super) fn remove(&mut self, path: PathBuf) -> io::Result<()> {
        let mut stack = vec![path];
        while let Some(parent) = stack.pop() {
            if self.lookup(key(&parent)).is_none() {
                continue;
            }
            self.directory(&parent, |name, kind| {
                if kind == Kind::Folder {
                    stack.push(parent.join(name.owned()));
                }
            })?;
            self.invalidate(key(&parent));
        }
        Ok(())
    }

    // Reclaim superseded snapshots after sustained file churn without rescanning
    // the drives. Leave the current file usable if the replacement cannot be written.
    pub(super) fn compact_if_needed(&mut self, cancelled: impl Fn() -> bool) -> io::Result<()> {
        if self.stale > 50_000 && self.stale > self.total / 4 {
            self.compact(cancelled)?;
        }
        Ok(())
    }

    fn compact(&mut self, cancelled: impl Fn() -> bool) -> io::Result<()> {
        let mut next = Self::default();
        let mut scratch = Block::default();
        for i in 0..=self.blocks.len() {
            if cancelled() {
                return Ok(());
            }
            let (block, dead, _) = self.load(i, &mut scratch, None)?.unwrap();
            let mut start = 0;
            for rows in block.rows.chunk_by(|a, b| a[1] == b[1]) {
                if !dead.contains(start) {
                    let path = PathBuf::from(OsString::from_wide(block.get(rows[0][1])));
                    let mut dir = Directory::default();
                    for (j, [_, _, flags]) in rows.iter().enumerate() {
                        dir.add(
                            block.original(*flags, block.lower(start + j)).owned(),
                            kind(*flags),
                        );
                    }
                    next.insert(path, dir)?;
                }
                start += rows.len();
            }
        }
        next.finish_scan();
        *self = next;
        Ok(())
    }

    // Prefer rare terms over common prefixes. Sample at most 64 KiB of
    // resident names without disk I/O. A poor estimate only affects speed.
    pub(super) fn select_probe(&self, terms: &mut [&str]) {
        if terms.len() < 2 {
            return;
        }
        let names = self
            .blocks
            .first()
            .and_then(|b| b.cached.as_ref())
            .unwrap_or(&self.pending)
            .names
            .as_bytes();
        let sample = &names[..names.len().min(65536)];
        let i = terms
            .iter()
            .enumerate()
            .min_by_key(|(_, term)| {
                let count = memchr::memmem::find_iter(sample, term.as_bytes())
                    .take(64)
                    .count();
                (count, std::cmp::Reverse(term.len()))
            })
            .unwrap()
            .0;
        terms.swap(0, i);
    }

    // A last resort for multiword searches. Check the directory once, then
    // only require the words missing from that path in its children.
    pub(super) fn search_paths(
        &self,
        terms: &[&str],
        cancelled: impl Fn() -> bool,
        mut visit: impl FnMut(Kind, &str, Source<'_>),
    ) -> io::Result<bool> {
        let mut scratch = self.scratch.borrow_mut();
        let mut required = Vec::with_capacity(terms.len());
        let mut folded = String::new();
        for i in 0..=self.blocks.len() {
            if cancelled() {
                return Ok(false);
            }
            let (block, dead, _) = self.load(i, &mut scratch, None)?.unwrap();
            let mut cursor = 0;
            while cursor < block.rows.len() {
                let start = cursor;
                let parent = block.rows[start][1];
                while cursor < block.rows.len() && block.rows[cursor][1] == parent {
                    cursor += 1;
                    if cursor.is_multiple_of(512) && cancelled() {
                        return Ok(false);
                    }
                }
                if dead.contains(start) {
                    continue;
                }
                let path = block.get(parent);
                folded.clear();
                super::query::append_folded(
                    &mut folded,
                    char::decode_utf16(path.iter().copied())
                        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)),
                );
                required.clear();
                required.extend(terms.iter().copied().filter(|t| !folded.contains(t)));
                if required.len() == terms.len() {
                    continue;
                }
                let depth = directory_depth(path);
                for row in start..cursor {
                    if row.is_multiple_of(512) && cancelled() {
                        return Ok(false);
                    }
                    let name = block.lower(row);
                    // At least one term must refer to the result itself.
                    if !required.iter().all(|word| name.contains(word))
                        || (required.is_empty() && !terms.iter().any(|word| name.contains(word)))
                    {
                        continue;
                    }
                    let flags = block.rows[row][2];
                    visit(
                        kind(flags),
                        name,
                        Source::Indexed(path, block.original(flags, name), depth),
                    );
                }
            }
        }
        Ok(true)
    }

    pub(super) fn search(
        &self,
        term: &str,
        parent_filter: Option<&str>,
        cancelled: impl Fn() -> bool,
        mut visit: impl FnMut(Kind, &str, Source<'_>),
    ) -> io::Result<bool> {
        // A filter like "*" or "-ext:lnk" needs every row. The delimiter
        // occurs exactly once per filename, including the last in each block.
        let term = if term.is_empty() { "\0" } else { term };
        let finder = memchr::memmem::Finder::new(term);
        let mut scratch = self.scratch.borrow_mut();
        for i in 0..=self.blocks.len() {
            if cancelled() {
                return Ok(false);
            }
            let Some((block, dead, first)) = self.load(i, &mut scratch, Some(&finder))? else {
                continue;
            };
            let mut pos = first;
            // A directory occupies a contiguous range. Test its path once,
            // only when a filename under it matches the selective term.
            let mut last_parent = None;
            let mut in_scope = true;
            let mut depth = 0;
            let mut matches = 0usize;
            let mut cursor = 0;
            loop {
                let rows = &block.rows[cursor..];
                // Avoid binary searches for adjacent matches on short queries.
                if rows.len() > 1 && rows[1][0] as usize <= pos {
                    cursor += if rows.len() == 2 || rows[2][0] as usize > pos {
                        1
                    } else {
                        rows.partition_point(|r| r[0] as usize <= pos) - 1
                    };
                }
                let [_, parent, flags] = block.rows[cursor];
                let end = block
                    .rows
                    .get(cursor + 1)
                    .map_or(block.names.len(), |row| row[0] as usize);
                if !dead.contains(cursor) {
                    if last_parent != Some(parent) {
                        last_parent = Some(parent);
                        let dir = block.get(parent);
                        depth = directory_depth(dir);
                        if let Some(filter) = parent_filter {
                            in_scope =
                                super::matches_parent(&String::from_utf16_lossy(dir), filter);
                        }
                    }
                    if in_scope {
                        let lower = block.lower(cursor);
                        visit(
                            kind(flags),
                            lower,
                            Source::Indexed(block.get(parent), block.original(flags, lower), depth),
                        );
                    }
                }
                cursor += 1;
                matches += 1;
                if matches.is_multiple_of(512) && cancelled() {
                    return Ok(false);
                }
                let Some(next) = finder.find(&block.names.as_bytes()[end..]) else {
                    break;
                };
                pos = end + next;
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalidation_preserves_adjacent_rows_across_words() {
        let mut dead = Obsolete::default();
        for (a, b) in [
            (0, 1),
            (63, 65),
            (127, 256),
            (257, 258),
            (5, 9),
            (7, 11),
            (266, 266),
        ] {
            dead.mark(a, b);
        }
        for i in 0..300 {
            assert_eq!(
                dead.contains(i),
                matches!(i,0|5..=10|63..=64|127..=255|257),
                "row {i}"
            );
        }
        assert_eq!(dead.0.len(), 5);
    }

    #[test]
    fn sparse_matches_cancel_and_spelling_survives_both_tiers() -> io::Result<()> {
        use std::cell::Cell;
        let mut catalog = Catalog::default();
        let raw = OsString::from_wide(&[0xd800, b'x' as u16]);
        for (root, budget) in [("C:\\cached", CACHE_BYTES), ("D:\\spilled", 0)] {
            let mut dir = Directory::default();
            for i in 0..2000 {
                dir.add(format!("sample-{i}").into(), Kind::File);
                dir.add(format!("other-{i}").into(), Kind::File);
            }
            dir.add(raw.clone(), Kind::File);
            dir.add("Résumé.txt".into(), Kind::File);
            catalog.insert(root.into(), dir)?;
            catalog.seal(budget)?;
        }
        let seen = Cell::new(0);
        assert!(!catalog.search(
            "sample",
            None,
            || seen.get() >= 1,
            |_, _, _| seen.set(seen.get() + 1)
        )?);
        assert_eq!(seen.get(), 512);
        let mut terms = ["sample", "-1912"];
        catalog.select_probe(&mut terms);
        assert_eq!(terms[0], "-1912");
        for root in [r"C:\cached", r"D:\spilled"] {
            for name in [&raw, &OsString::from("Résumé.txt")] {
                let path = Path::new(root).join(name);
                assert_eq!(catalog.favorite(&path).unwrap().path, path);
            }
        }
        let mut hits = vec![];
        catalog.search("x", None, || false, |k, _, s| hits.push(s.hit(k)))?;
        assert_eq!(
            hits.iter()
                .filter(|h| h.path.file_name() == Some(raw.as_os_str()))
                .count(),
            2
        );
        Ok(())
    }

    #[test]
    fn spilled_directories_survive_replacement_removal_and_compaction() -> io::Result<()> {
        let mut catalog = Catalog::default();
        let parent = PathBuf::from(r"C:\files");
        let child = parent.join("folder");
        let mut dir = Directory::default();
        dir.add("folder".into(), Kind::Folder);
        catalog.insert(parent.clone(), dir)?;
        let mut dir = Directory::default();
        dir.add("old.txt".into(), Kind::File);
        catalog.insert(child.clone(), dir)?;
        let mut filler = Directory::default();
        for i in 0..12000 {
            filler.add(format!("item-number-{i}.txt").into(), Kind::File);
        }
        catalog.insert(PathBuf::from(r"C:\bulk"), filler)?;
        catalog.seal(0)?;
        catalog.finish_scan();
        let mut next = Directory::default();
        next.add("Résumé.txt".into(), Kind::File);
        catalog.insert(child.clone(), next)?;
        catalog.finish_scan();
        assert!(!catalog.blocks.is_empty());
        assert!(catalog.favorite(&parent.join("folder")).is_some());
        assert!(catalog.favorite(&child.join("old.txt")).is_none());
        let mut hits = Vec::new();
        catalog.search("old.txt", None, || false, |k, _, s| hits.push(s.hit(k)))?;
        assert!(hits.is_empty());
        catalog.compact(|| false)?;
        catalog.search("resume", None, || false, |k, _, s| hits.push(s.hit(k)))?;
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].path, child.join("Résumé.txt"));
        catalog.remove(parent)?;
        assert!(catalog.favorite(&child.join("Résumé.txt")).is_none());
        assert!(
            catalog
                .favorite(Path::new(r"C:\bulk\item-number-1.txt"))
                .is_some()
        );
        Ok(())
    }
}
