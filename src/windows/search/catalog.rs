//! Append-only search blocks. Only the current block and a directory lookup
//! stay resident. The OS can reclaim the temporary file's cache at any time.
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

// Lowercase byte offset, parent and filename offsets into the UTF-16 pool,
// and folder flag. Windows names are losslessly reconstructed only for hits.
type Row = [u32; 4];
#[derive(Default)]
struct Block {
    names: Vec<u8>,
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
        self.names.len() + self.rows.len() * 16 + self.wide.len() * 2
    }
    fn write(&self, file: &mut File) -> io::Result<Stored> {
        let pos = file.seek(SeekFrom::End(0))?;
        file.write_all(&self.names)?;
        file.write_all(bytemuck::cast_slice(&self.rows))?;
        file.write_all(bytemuck::cast_slice(&self.wide))?;
        Ok(Stored {
            pos,
            names: self.names.len(),
            rows: self.rows.len(),
            wide: self.wide.len(),
            dead: Vec::new(),
        })
    }
    fn read_details(&mut self, mut file: &File, info: &Stored) -> io::Result<()> {
        self.rows.resize(info.rows, [0; 4]);
        self.wide.resize(info.wide, 0);
        file.read_exact(bytemuck::cast_slice_mut(&mut self.rows))?;
        file.read_exact(bytemuck::cast_slice_mut(&mut self.wide))
    }
}

struct Stored {
    pos: u64,
    names: usize,
    rows: usize,
    wide: usize,
    dead: Vec<bool>,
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
    blocks: Vec<Stored>,
    pending: Block,
    dead: Vec<bool>,
    // Freeze the initial lookup into a dense array. Only subsequent changes
    // need hash table spare capacity. start == end marks an invalidated slot.
    base: Box<[(u64, Location)]>,
    dirs: HashMap<u64, Location>,
    stale: usize,
    total: usize,
}

pub(super) enum Source<'a> {
    Existing(&'a Hit),
    Indexed(&'a [u16], &'a [u16]),
}
impl Source<'_> {
    pub(super) fn hit(self, kind: Kind) -> Hit {
        match self {
            Source::Existing(hit) => hit.clone(),
            Source::Indexed(parent, name) => {
                let name = OsString::from_wide(name);
                Hit {
                    kind,
                    path: PathBuf::from(OsString::from_wide(parent)).join(&name),
                    name: name.to_string_lossy().into_owned(),
                }
            }
        }
    }
}

impl Catalog {
    pub(super) fn insert(&mut self, path: PathBuf, dir: Directory) -> io::Result<()> {
        if self.pending.bytes() >= BLOCK {
            if self.file.is_none() {
                self.file = Some(tempfile::tempfile()?);
            }
            let mut stored = self.pending.write(self.file.as_mut().unwrap())?;
            stored.dead = std::mem::take(&mut self.dead);
            self.blocks.push(stored);
            self.pending.names.clear();
            self.pending.rows.clear();
            self.pending.wide.clear();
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
        block.names.extend_from_slice(dir.names.as_bytes());
        for (offset, name, kind) in dir.items {
            let name = block.push(&name);
            block.rows.push([
                base + offset as u32,
                parent,
                name,
                u32::from(kind == Kind::Folder),
            ]);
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
        if dead.len() < loc.end as usize {
            dead.resize(loc.end as usize, false);
        }
        dead[loc.start as usize..loc.end as usize].fill(true);
        self.stale += (loc.end - loc.start) as usize;
    }

    fn directory(&self, path: &Path, mut visit: impl FnMut(&[u16], Kind)) -> io::Result<()> {
        let Some(loc) = self.lookup(key(path)) else {
            return Ok(());
        };
        let mut scratch = Block::default();
        let block = if let Some(info) = self.blocks.get(loc.block as usize) {
            let mut file = self.file.as_ref().unwrap();
            file.seek(SeekFrom::Start(info.pos + info.names as u64))?;
            scratch.read_details(file, info)?;
            &scratch
        } else {
            &self.pending
        };
        for [_, _, name, folder] in &block.rows[loc.start as usize..loc.end as usize] {
            visit(
                block.get(*name),
                if *folder == 1 {
                    Kind::Folder
                } else {
                    Kind::File
                },
            );
        }
        Ok(())
    }

    pub(super) fn favorite(&self, path: &Path) -> Option<Hit> {
        let name = path.file_name()?;
        let mut hit = None;
        self.directory(path.parent()?, |wide, kind| {
            if wide.iter().copied().eq(name.encode_wide()) {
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
                    stack.push(parent.join(OsString::from_wide(name)));
                }
            })?;
            self.invalidate(key(&parent));
        }
        Ok(())
    }

    // Reclaim superseded snapshots after sustained file churn without rescanning
    // the drives. Leave the current file usable if the replacement cannot be written.
    pub(super) fn compact_if_needed(&mut self) -> io::Result<()> {
        if self.stale > 50_000 && self.stale > self.total / 4 {
            self.compact()?;
        }
        Ok(())
    }

    fn compact(&mut self) -> io::Result<()> {
        let mut next = Self::default();
        let mut scratch = Block::default();
        for i in 0..=self.blocks.len() {
            let (block, dead) = if let Some(info) = self.blocks.get(i) {
                let mut file = self.file.as_ref().unwrap();
                file.seek(SeekFrom::Start(info.pos + info.names as u64))?;
                scratch.read_details(file, info)?;
                (&scratch, &info.dead)
            } else {
                (&self.pending, &self.dead)
            };
            let mut start = 0;
            for rows in block.rows.chunk_by(|a, b| a[1] == b[1]) {
                if !dead.get(start).copied().unwrap_or(false) {
                    let path = PathBuf::from(OsString::from_wide(block.get(rows[0][1])));
                    let mut dir = Directory::default();
                    for [_, _, name, folder] in rows {
                        dir.add(
                            OsString::from_wide(block.get(*name)),
                            if *folder == 1 {
                                Kind::Folder
                            } else {
                                Kind::File
                            },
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

    pub(super) fn search(
        &self,
        term: &str,
        cancelled: impl Fn() -> bool,
        mut visit: impl FnMut(Kind, &str, Source<'_>),
    ) -> io::Result<bool> {
        debug_assert!(!term.is_empty());
        let finder = memchr::memmem::Finder::new(term);
        let mut scratch = Block::default();
        for i in 0..=self.blocks.len() {
            if cancelled() {
                return Ok(false);
            }
            let (block, dead, first) = if let Some(info) = self.blocks.get(i) {
                let mut file = self.file.as_ref().unwrap();
                file.seek(SeekFrom::Start(info.pos))?;
                scratch.names.resize(info.names, 0);
                file.read_exact(&mut scratch.names)?;
                let Some(pos) = finder.find(&scratch.names) else {
                    continue;
                };
                scratch.read_details(file, info)?;
                (&scratch, &info.dead, pos)
            } else {
                let Some(pos) = finder.find(&self.pending.names) else {
                    continue;
                };
                (&self.pending, &self.dead, pos)
            };
            let mut pos = first;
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
                let [start, parent, name, folder] = block.rows[cursor];
                let end = block
                    .rows
                    .get(cursor + 1)
                    .map_or(block.names.len(), |row| row[0] as usize);
                if !dead.get(cursor).copied().unwrap_or(false) {
                    let lower = std::str::from_utf8(&block.names[start as usize..end - 1])
                        .map_err(io::Error::other)?;
                    visit(
                        if folder == 1 {
                            Kind::Folder
                        } else {
                            Kind::File
                        },
                        lower,
                        Source::Indexed(block.get(parent), block.get(name)),
                    );
                }
                cursor += 1;
                if cursor % 2048 == 0 && cancelled() {
                    return Ok(false);
                }
                let Some(next) = finder.find(&block.names[end..]) else {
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
        catalog.finish_scan();
        let mut next = Directory::default();
        next.add("Résumé.txt".into(), Kind::File);
        catalog.insert(child.clone(), next)?;
        catalog.finish_scan();
        assert!(!catalog.blocks.is_empty());
        assert!(catalog.favorite(&parent.join("folder")).is_some());
        assert!(catalog.favorite(&child.join("old.txt")).is_none());
        let mut hits = Vec::new();
        catalog.search("old.txt", || false, |k, _, s| hits.push(s.hit(k)))?;
        assert!(hits.is_empty());
        catalog.compact()?;
        catalog.search("résumé", || false, |k, _, s| hits.push(s.hit(k)))?;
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
