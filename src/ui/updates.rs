use std::{
    env, fs, io,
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
    update::{self, PortableInstall, Release},
};

const FIRST_CHECK_DELAY: Duration = Duration::from_secs(5);
const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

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
        Self {
            status: Status::Idle,
            release: None,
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
            eprintln!("Couldn’t remember the HexNotch update notification: {error}");
            true
        }
    }
}
