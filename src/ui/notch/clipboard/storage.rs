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
use crate::windows::clipboard::{ImageFormat, ImageKind, Payload};

type StorageResult<T> = Result<T, Box<dyn std::error::Error>>;
pub(super) type Snapshot = Vec<(usize, bool, Arc<Payload>)>;

enum Change {
    Save(Snapshot),
    Remove,
}

enum Command {
    Write,
    Flush(async_channel::Sender<()>),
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
                            eprintln!("Clipboard storage failed: {error}");
                        }
                        let _ = results.try_send(result.is_ok());
                    }
                    if let Command::Flush(done) = command {
                        let _ = done.try_send(());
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

    pub(super) fn flush(&self) -> async_channel::Receiver<()> {
        let (done, wait) = async_channel::bounded(1);
        let _ = self.commands.send(Command::Flush(done));
        wait
    }
}

pub(super) fn load(path: &Path) -> StorageResult<Vec<(bool, Payload)>> {
    if !path.try_exists()? {
        return Ok(Vec::new());
    }
    // Opening read/write allows SQLite to recover an interrupted transaction.
    let database = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let mut query = database.prepare(
        "SELECT pinned, text_value, paths, png, dib_v5, dib
         FROM history JOIN items USING (id) ORDER BY position",
    )?;
    let mut rows = query.query([])?;
    let mut history = Vec::new();
    while let Some(row) = rows.next()? {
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
        history.push((row.get(0)?, payload));
    }
    Ok(history)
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
        ); DELETE FROM history;",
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
        match payload.as_ref() {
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
