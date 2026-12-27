use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

pub(super) const MISSING: &str = "Add your KLIPY API key to get started.";

fn path() -> io::Result<PathBuf> {
    crate::appearance::settings_directory()
        .map(|p| p.join("klipy.key"))
        .ok_or_else(|| io::Error::other("Settings folder unavailable"))
}
pub(super) fn environment() -> Option<String> {
    std::env::var("KLIPY_API_KEY")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}
pub(super) fn saved() -> Option<String> {
    fs::read_to_string(path().ok()?)
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}
pub(super) fn load() -> Option<String> {
    environment().or_else(saved)
}
pub(super) fn store(value: Option<&str>) -> io::Result<()> {
    write_key(&path()?, value)
}
fn write_key(path: &Path, value: Option<&str>) -> io::Result<()> {
    let Some(key) = value.map(str::trim) else {
        return match fs::remove_file(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        };
    };
    if key.is_empty()
        || key.chars().any(|c| c.is_whitespace() || c.is_control())
        || key == "."
        || key == ".."
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(key.as_bytes())?;
    file.persist(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replace_and_remove_without_overwriting_on_bad_input() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("settings/klipy.key");
        write_key(&path, Some("  first\n"))?;
        assert_eq!(fs::read_to_string(&path)?, "first");
        assert!(write_key(&path, Some(" ")).is_err());
        assert!(write_key(&path, Some("two words")).is_err());
        assert_eq!(fs::read_to_string(&path)?, "first");
        write_key(&path, Some("replacement"))?;
        assert_eq!(fs::read_to_string(&path)?, "replacement");
        write_key(&path, None)?;
        assert!(!path.exists());
        write_key(&path, None)
    }
}
