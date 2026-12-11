use std::{
    fs::{self, File, Metadata, OpenOptions, Permissions},
    io,
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

#[cfg(any(target_vendor = "apple", target_os = "linux"))]
pub(in crate::desktop) fn rename_new(source: &Path, destination: &Path) -> io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    renameat_with(CWD, source, CWD, destination, RenameFlags::NOREPLACE).map_err(Into::into)
}

#[cfg(not(any(target_vendor = "apple", target_os = "linux")))]
pub(in crate::desktop) fn rename_new(_: &Path, _: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

pub(in crate::desktop) fn publish_new(staging: &Path, path: &Path) -> io::Result<()> {
    #[cfg(any(target_vendor = "apple", target_os = "linux"))]
    {
        rename_new(staging, path)
    }
    #[cfg(not(any(target_vendor = "apple", target_os = "linux")))]
    {
        fs::hard_link(staging, path)
    }
}

pub(in crate::desktop) fn stage_file(
    path: &Path,
    permissions: Option<Permissions>,
    write: impl FnOnce(&mut File) -> io::Result<()>,
    publish_file: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<Metadata> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let staging = parent.join(format!(
        ".datastudio-{}-{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&staging)?;
    let result = (|| {
        write(&mut file)?;
        if let Some(permissions) = permissions {
            file.set_permissions(permissions)?;
        }
        file.sync_all()?;
        let metadata = file.metadata()?;
        drop(file);
        publish_file(&staging)?;
        Ok(metadata)
    })();
    let _ = fs::remove_file(staging);
    result
}
