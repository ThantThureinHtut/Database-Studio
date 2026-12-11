use super::FileIdentity;
use libsqlite3_sys as sqlite;
use std::{
    fs::File,
    io,
    os::windows::io::{AsHandle, AsRawHandle, BorrowedHandle},
    path::Path,
    ptr::{self, NonNull},
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ID_INFO, FILE_NAME_OPENED, FileIdInfo, GetFileInformationByHandleEx,
    GetFinalPathNameByHandleW, GetVolumeInformationByHandleW, VOLUME_NAME_GUID,
};

pub(super) fn at_path(path: &Path) -> io::Result<Option<FileIdentity>> {
    let file = File::open(path)?;
    if !file.metadata()?.is_file() {
        return Ok(None);
    }
    Ok(from_handle(file.as_handle()))
}

// The caller owns the open connection or holds SQLx's connection handle lock.
pub(super) unsafe fn from_sqlite(db: NonNull<sqlite::sqlite3>) -> Option<FileIdentity> {
    let mut handle: std::os::windows::io::RawHandle = ptr::null_mut();
    // The bundled Windows VFS writes its existing main file HANDLE into this slot.
    let rc = unsafe {
        sqlite::sqlite3_file_control(
            db.as_ptr(),
            c"main".as_ptr(),
            sqlite::SQLITE_FCNTL_WIN32_GET_HANDLE,
            ptr::from_mut(&mut handle).cast(),
        )
    };
    if rc != sqlite::SQLITE_OK || handle.is_null() {
        return None;
    }
    // SQLite retains ownership. No handle is closed or kept past this call.
    from_handle(unsafe { BorrowedHandle::borrow_raw(handle) })
}

fn from_handle(handle: BorrowedHandle<'_>) -> Option<FileIdentity> {
    let raw = handle.as_raw_handle();
    let mut filesystem = [0u16; 16];
    let mut info = FILE_ID_INFO::default();
    // All buffers live through these synchronous calls. Requesting the size of
    // a volume-GUID path also excludes SMB shares, which have no such path.
    unsafe {
        if GetFinalPathNameByHandleW(raw, ptr::null_mut(), 0, FILE_NAME_OPENED | VOLUME_NAME_GUID)
            == 0
            || GetVolumeInformationByHandleW(
                raw,
                ptr::null_mut(),
                0,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                filesystem.as_mut_ptr(),
                filesystem.len() as u32,
            ) == 0
        {
            return None;
        }
        let end = filesystem.iter().position(|unit| *unit == 0)?;
        let name = String::from_utf16(&filesystem[..end]).ok()?;
        if !(name.eq_ignore_ascii_case("NTFS") || name.eq_ignore_ascii_case("ReFS")) {
            return None;
        }
        if GetFileInformationByHandleEx(
            raw,
            FileIdInfo,
            ptr::from_mut(&mut info).cast(),
            size_of::<FILE_ID_INFO>() as u32,
        ) == 0
        {
            return None;
        }
    }
    let id = u128::from_le_bytes(info.FileId.Identifier);
    (info.VolumeSerialNumber != 0 && id != 0).then_some(FileIdentity(info.VolumeSerialNumber, id))
}
