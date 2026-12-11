pub(super) mod file;

use std::{
    ffi::OsStr,
    fs::{self, DirBuilder},
    io,
    path::{Path, PathBuf},
};

const MAX_NAMES: u16 = 256;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct ConnectionFolder(PathBuf);

impl ConnectionFolder {
    pub fn create(parent: &Path, name: &str) -> io::Result<Self> {
        let parent = parent.canonicalize()?;
        let stem: String = name
            .chars()
            .take(60)
            .map(|c| {
                if c.is_alphanumeric() || matches!(c, '-' | '_') {
                    c
                } else {
                    '-'
                }
            })
            .collect();
        let stem = stem.trim_matches('-');
        let stem = if stem.is_empty() { "Connection" } else { stem };
        for number in 1..=MAX_NAMES {
            let folder = parent.join(numbered(stem, number));
            match private_dir(&folder) {
                Ok(()) => {
                    if let Err(error) = private_dir(&folder.join("queries")) {
                        let _ = fs::remove_dir(&folder);
                        return Err(error);
                    }
                    return Ok(Self(folder));
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
        Err(io::ErrorKind::AlreadyExists.into())
    }

    pub fn restore(path: PathBuf) -> Option<Self> {
        (path.is_absolute() && path.file_name().is_some()).then_some(Self(path))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn profile_file(&self) -> io::Result<PathBuf> {
        validate_directory(self.path())?;
        Ok(self.0.join("connection.json"))
    }

    pub fn query_dir(&self) -> io::Result<PathBuf> {
        let path = self.0.join("queries");
        validate_directory(&path)?;
        Ok(path)
    }
}

pub(super) fn create_default_folder(base: &Path, name: &str) -> io::Result<ConnectionFolder> {
    fs::create_dir_all(base)?;
    ConnectionFolder::create(base, name)
}

pub(super) fn numbered_filenames(name: &str) -> io::Result<impl Iterator<Item = String>> {
    let path = Path::new(name);
    if path.file_name() != Some(OsStr::new(name)) || name.chars().any(char::is_control) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let stem = path
        .file_stem()
        .and_then(OsStr::to_str)
        .ok_or(io::ErrorKind::InvalidInput)?;
    let ext = path.extension().and_then(OsStr::to_str);
    Ok((1..=MAX_NAMES).map(move |number| {
        let mut name = numbered(stem, number);
        if let Some(ext) = ext {
            name.push('.');
            name.push_str(ext);
        }
        name
    }))
}

fn numbered(stem: &str, number: u16) -> String {
    if number == 1 {
        stem.to_owned()
    } else {
        format!("{stem}-{number}")
    }
}

pub(super) fn private_dir(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        DirBuilder::new().mode(0o700).create(path)
    }
    #[cfg(not(unix))]
    DirBuilder::new().create(path)
}

fn validate_directory(path: &Path) -> io::Result<()> {
    if path.canonicalize()? != path || !fs::symlink_metadata(path)?.is_dir() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(())
}
