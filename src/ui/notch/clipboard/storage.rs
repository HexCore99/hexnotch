use std::{
    ffi::OsString,
    fs, io,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use crossbeam_channel::Sender;
use rusqlite::{Connection, OpenFlags, params};

use crate::appearance::settings_directory;
use crate::windows::clipboard::{GifData, ImageFormat, ImageKind, Payload};

type StorageResult<T> = Result<T, Box<dyn std::error::Error>>;
pub(super) type Snapshot = Vec<(usize, bool, Arc<Payload>)>;

enum Change {
    Save(Snapshot),
    Remove,
}

enum Command {
    Write,
    Flush(async_channel::Sender<bool>),
}

pub(super) struct Store {
    pending: Arc<Mutex<Option<Change>>>,
    commands: Sender<Command>,
}

impl Store {
    pub(super) fn path() -> Option<PathBuf> {
        settings_directory().map(|directory| directory.join("clipboard-history.sqlite3"))
    }

    pub(super) fn start(path: PathBuf) -> io::Result<(Self, async_channel::Receiver<bool>)> {
        let (commands, receiver) = crossbeam_channel::unbounded();
        let (results, updates) = async_channel::unbounded();
        let pending = Arc::new(Mutex::<Option<Change>>::new(None));
        let worker_pending = pending.clone();
        std::thread::Builder::new()
            .name("clipboard-storage".into())
            .spawn(move || {
                let mut replace = true;
                let mut saved = true;
                while let Ok(command) = receiver.recv() {
                    let change = worker_pending.lock().unwrap().take();
                    if let Some(change) = change {
                        let result = match change {
                            Change::Save(items) => {
                                save(&path, &items, replace).inspect(|_| replace = false)
                            }
                            Change::Remove => {
                                replace = true;
                                match fs::remove_file(&path) {
                                    Err(error) if error.kind() != io::ErrorKind::NotFound => {
                                        Err(error.into())
                                    }
                                    _ => Ok(()),
                                }
                            }
                        };
                        if let Err(error) = &result {
                            crate::diagnostic_error!("Clipboard storage failed: {error}");
                        }
                        saved = result.is_ok();
                        let _ = results.try_send(saved);
                    }
                    if let Command::Flush(done) = command {
                        let _ = done.try_send(saved);
                    }
                }
            })?;
        Ok((Self { pending, commands }, updates))
    }

    pub(super) fn write(&self, items: Option<Snapshot>) {
        let change = items.map_or(Change::Remove, Change::Save);
        if self.pending.lock().unwrap().replace(change).is_none() {
            let _ = self.commands.send(Command::Write);
        }
    }

    pub(super) fn flush(&self) -> async_channel::Receiver<bool> {
        let (done, wait) = async_channel::bounded(1);
        let _ = self.commands.send(Command::Flush(done));
        wait
    }
}

// Only persistent histories use temporary files. The file has no shared
// handles and Windows deletes it when the last snapshot drops its handle.
pub(super) fn cache_image(bytes: &[u8]) -> io::Result<Mutex<fs::File>> {
    use std::io::Write;
    let mut file = tempfile::tempfile()?;
    file.write_all(bytes)?;
    Ok(Mutex::new(file))
}

// Borrow nonpersistent GIFs. Only materialize a cached animation while a
// background save, paste, preview or drag actually needs the original bytes.
pub(super) fn gif_bytes(data: &GifData) -> io::Result<std::borrow::Cow<'_, [u8]>> {
    match data {
        GifData::Memory(bytes) => Ok(std::borrow::Cow::Borrowed(bytes)),
        GifData::Cached(file) => read_image(file).map(std::borrow::Cow::Owned),
    }
}

pub(super) fn read_image(file: &Mutex<fs::File>) -> io::Result<Vec<u8>> {
    use std::io::{Read, Seek};
    let mut file = file
        .lock()
        .map_err(|_| io::Error::other("Image cache unavailable"))?;
    file.rewind()?;
    let mut bytes = Vec::with_capacity(file.metadata()?.len() as usize);
    file.read_to_end(&mut bytes)?;
    Ok(bytes)
}

pub(super) fn load(path: &Path, mut visit: impl FnMut(bool, Payload)) -> StorageResult<()> {
    if !path.try_exists()? {
        return Ok(());
    }
    // Opening read/write allows SQLite to recover an interrupted transaction.
    let database = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    // Sort only the light history rows. Sorting joined image blobs would make
    // SQLite buffer the entire clipboard before we can process the first item.
    let mut order = database.prepare("SELECT id, pinned FROM history ORDER BY position DESC")?;
    // Keep the items layout compatible with older builds that insert six values.
    let mut query = database.prepare(if database.table_exists(None, "gif_data")? {
        "SELECT items.*, gif_data.bytes FROM items LEFT JOIN gif_data USING(id) WHERE items.id = ?"
    } else {
        "SELECT items.*, NULL FROM items WHERE id = ?"
    })?;
    let mut entries = order.query([])?;
    while let Some(entry) = entries.next()? {
        let mut item = query.query([entry.get::<_, i64>(0)?])?;
        let Some(row) = item.next()? else {
            continue;
        };
        let payload = if let Some(text) = row.get::<_, Option<String>>(1)? {
            Payload::Text(text)
        } else if let Some(paths) = row.get::<_, Option<String>>(2)? {
            let paths: Vec<Vec<u16>> = serde_json::from_str(&paths)?;
            Payload::Files(
                paths
                    .into_iter()
                    .map(|wide| OsString::from_wide(&wide).into())
                    .collect(),
            )
        } else if let Some(bytes) = row.get(6)? {
            Payload::Gif(GifData::Memory(bytes))
        } else {
            let mut formats = Vec::new();
            for (column, kind) in [
                (3, ImageKind::Png),
                (4, ImageKind::DibV5),
                (5, ImageKind::Dib),
            ] {
                if let Some(bytes) = row.get(column)? {
                    formats.push(ImageFormat { kind, bytes });
                }
            }
            Payload::Image(formats)
        };
        visit(entry.get(1)?, payload);
    }
    Ok(())
}

fn save(path: &Path, history: &Snapshot, replace: bool) -> StorageResult<()> {
    fs::create_dir_all(path.parent().unwrap())?;
    let mut database = Connection::open(path)?;
    database.pragma_update(None, "secure_delete", true)?;
    let transaction = database.transaction()?;
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS history (
            id INTEGER PRIMARY KEY, position INTEGER NOT NULL, pinned INTEGER NOT NULL
        ); CREATE TABLE IF NOT EXISTS items (
            id INTEGER PRIMARY KEY,
            text_value TEXT, paths TEXT, png BLOB, dib_v5 BLOB, dib BLOB
        ); CREATE TABLE IF NOT EXISTS gif_data (id INTEGER PRIMARY KEY, bytes BLOB NOT NULL);
        CREATE TRIGGER IF NOT EXISTS remove_gif AFTER DELETE ON items
        BEGIN DELETE FROM gif_data WHERE id = OLD.id; END;
        DELETE FROM history;",
    )?;
    if replace {
        transaction.execute("DELETE FROM items", [])?;
    }
    let mut insert_order = transaction.prepare("INSERT INTO history VALUES (?, ?, ?)")?;
    let mut insert_item = transaction.prepare("INSERT INTO items VALUES (?, ?, ?, ?, ?, ?)")?;
    let mut exists = transaction.prepare("SELECT EXISTS(SELECT 1 FROM items WHERE id = ?)")?;
    for (position, (id, pinned, payload)) in history.iter().enumerate() {
        let id = *id as i64;
        insert_order.execute(params![id, position as u32, pinned])?;
        if !replace && exists.query_row([id], |row| row.get::<_, bool>(0))? {
            continue;
        }
        let mut text = None;
        let mut paths = None;
        let mut png = None;
        let mut dib_v5 = None;
        let mut dib = None;
        let cached;
        match payload.as_ref() {
            Payload::CachedPng(file) => {
                cached = read_image(file)?;
                png = Some(cached.as_slice());
            }
            Payload::Gif(data) => {
                let bytes = gif_bytes(data)?;
                transaction.execute(
                    "INSERT INTO gif_data VALUES (?, ?)",
                    params![id, bytes.as_ref()],
                )?;
            }
            Payload::Text(value) => text = Some(value),
            Payload::Files(files) => {
                let wide: Vec<Vec<_>> = files
                    .iter()
                    .map(|path| path.as_os_str().encode_wide().collect())
                    .collect();
                paths = Some(serde_json::to_string(&wide)?);
            }
            Payload::Image(formats) => {
                for format in formats {
                    *match format.kind {
                        ImageKind::Png => &mut png,
                        ImageKind::DibV5 => &mut dib_v5,
                        ImageKind::Dib => &mut dib,
                    } = Some(format.bytes.as_slice());
                }
            }
        }
        insert_item.execute(params![id, text, paths, png, dib_v5, dib])?;
    }
    drop(exists);
    drop(insert_item);
    drop(insert_order);
    transaction.execute(
        "DELETE FROM items WHERE id NOT IN (SELECT id FROM history)",
        [],
    )?;
    transaction.commit()?;
    Ok(())
}
