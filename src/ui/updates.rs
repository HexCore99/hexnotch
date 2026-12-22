use std::{
    env, fs,
    io::{self, Write},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use gpui::*;
use semver::Version;

use crate::{
    appearance::settings_directory,
    update::{self, CURRENT_VERSION, PortableInstall, Release},
};

const FIRST_CHECK_DELAY: Duration = Duration::from_secs(5);
const CHECK_INTERVAL: Duration = Duration::from_secs(60 * 60);

pub(super) enum Status {
    Idle,
    Checking,
    CheckFailed,
    UpToDate,
    Downloading { percent: u64 },
    Restarting,
}

pub(super) struct Updates {
    pub status: Status,
    pub release: Option<Release>,
    pub available_version: Option<Version>,
    pub error: Option<String>,
    pub install: Result<(), &'static str>,
    install_error: Option<String>,
}

impl Updates {
    pub fn new(cx: &mut Context<Self>) -> Self {
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            executor.timer(FIRST_CHECK_DELAY).await;
            while this.update(cx, Self::check).is_ok() {
                executor.timer(CHECK_INTERVAL).await;
            }
        })
        .detach();
        let install_error = env::var("WI_NOTCH_UPDATE_FAILURE").ok();
        let current = Version::parse(CURRENT_VERSION).unwrap();
        let available_version =
            settings_directory().and_then(|dir| cached_available_version(&dir, &current));
        Self {
            status: Status::Idle,
            release: None,
            available_version,
            error: install_error.clone(),
            install: PortableInstall::detect().map(|_| ()),
            install_error,
        }
    }

    pub fn busy(&self) -> bool {
        matches!(
            self.status,
            Status::Checking | Status::Downloading { .. } | Status::Restarting
        )
    }

    pub fn check(&mut self, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        self.status = Status::Checking;
        self.error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async { update::check() })
                .await;
            let _ = this.update(cx, |updates, cx| {
                updates.status = Status::Idle;
                match result {
                    Ok(release) => {
                        if release.is_none() {
                            updates.status = Status::UpToDate;
                        }
                        let available_version =
                            release.as_ref().map(|release| release.version.clone());
                        if updates.available_version != available_version {
                            if let Some(directory) = settings_directory()
                                && let Err(error) =
                                    save_available_version(&directory, available_version.as_ref())
                            {
                                crate::diagnostic_error!(
                                    "Couldn’t remember the available HexNotch update: {error}"
                                );
                            }
                            updates.available_version = available_version;
                        }
                        updates.release = release;
                        updates.error = updates.install_error.clone();
                        updates.install = PortableInstall::detect().map(|_| ());
                    }
                    Err(error) => {
                        updates.status = Status::CheckFailed;
                        updates.release = None;
                        updates.error = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn download(&mut self, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        let Some(release) = self.release.clone() else {
            return;
        };
        let install = match PortableInstall::detect() {
            Ok(install) => install,
            Err(reason) => {
                self.install = Err(reason);
                cx.notify();
                return;
            }
        };
        self.status = Status::Downloading { percent: 0 };
        self.error = None;
        self.install_error = None;
        cx.notify();

        let size = release.size;
        let bytes = Arc::new(AtomicU64::new(0));
        let progress = bytes.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            loop {
                executor.timer(Duration::from_millis(150)).await;
                let percent = progress.load(Ordering::Relaxed) * 100 / size;
                let active = this.update(cx, |updates, cx| {
                    let Status::Downloading { percent: previous } = &mut updates.status else {
                        return false;
                    };
                    if *previous != percent {
                        *previous = percent;
                        cx.notify();
                    }
                    true
                });
                if !active.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    install.prepare(&release, |received| {
                        bytes.store(received, Ordering::Relaxed)
                    })
                })
                .await;
            let _ = this.update(cx, |updates, cx| {
                match result {
                    Ok(()) => {
                        updates.status = Status::Restarting;
                        cx.quit();
                    }
                    Err(error) => {
                        updates.status = Status::Idle;
                        updates.install_error = Some(error.clone());
                        updates.error = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

// Store only the version for the persistent indicator. Download metadata
// still comes from a successful GitHub check.
fn cached_available_version(directory: &Path, current: &Version) -> Option<Version> {
    let version = fs::read_to_string(directory.join("available-update")).ok()?;
    Version::parse(version.trim())
        .ok()
        .filter(|version| version > current)
}

fn save_available_version(directory: &Path, version: Option<&Version>) -> io::Result<()> {
    let path = directory.join("available-update");
    if let Some(version) = version {
        fs::create_dir_all(directory)?;
        let mut temp = tempfile::NamedTempFile::new_in(directory)?;
        write!(temp, "{version}")?;
        temp.persist(path)?;
    } else if let Err(error) = fs::remove_file(path)
        && error.kind() != io::ErrorKind::NotFound
    {
        return Err(error);
    }
    Ok(())
}

pub(super) fn claim_notice(version: &Version) -> bool {
    let Some(directory) = settings_directory().map(|directory| directory.join("update-notices"))
    else {
        return true;
    };
    let result = fs::create_dir_all(&directory)
        .and_then(|_| fs::File::create_new(directory.join(version.to_string())));
    match result {
        Ok(_) => true,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => false,
        Err(error) => {
            crate::diagnostic_error!("Couldn’t remember the HexNotch update notification: {error}");
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{cached_available_version, save_available_version};
    use semver::Version;
    use std::io;

    #[test]
    fn available_update_survives_restart_until_installed() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let installed = Version::new(1, 4, 0);
        let latest = Version::new(1, 5, 0);
        save_available_version(directory.path(), Some(&Version::new(1, 4, 1)))?;
        save_available_version(directory.path(), Some(&latest))?;
        assert_eq!(
            cached_available_version(directory.path(), &installed),
            Some(latest.clone()),
        );
        assert_eq!(cached_available_version(directory.path(), &latest), None);
        assert_eq!(
            cached_available_version(directory.path(), &Version::new(1, 6, 0)),
            None
        );
        save_available_version(directory.path(), None)?;
        assert_eq!(cached_available_version(directory.path(), &installed), None);
        Ok(())
    }
}
