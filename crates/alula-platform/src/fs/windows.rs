use super::FileStamp;
use std::{
    ffi::OsStr,
    fs::{File, OpenOptions},
    io::{self, Result},
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
};
use windows_sys::Win32::Storage::FileSystem::{
    DELETE, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_READ_ATTRIBUTES, FILE_RENAME_INFO, FILE_SHARE_READ, FILE_SHARE_WRITE, FileRenameInfo,
    SetFileInformationByHandle,
};

pub(super) struct Directory {
    pub(super) path: PathBuf,
    // Deny delete sharing on each checked directory until the operation ends.
    _parents: Vec<File>,
}

fn check_entry(file: &File, directory: bool) -> Result<std::fs::Metadata> {
    let meta = file.metadata()?;
    let expected = if directory {
        meta.is_dir()
    } else {
        meta.is_file()
    };
    if !expected || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(super::invalid_path());
    }
    Ok(meta)
}

impl Directory {
    pub(super) fn open(root: &Path, parent: &Path) -> Result<Self> {
        let mut path = std::path::absolute(root)?;
        let mut parents = Vec::new();
        for part in std::iter::once(None).chain(parent.iter().map(Some)) {
            if let Some(name) = part {
                path.push(name);
            }
            let handle = OpenOptions::new()
                .access_mode(FILE_READ_ATTRIBUTES)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
                .open(&path)?;
            check_entry(&handle, true)?;
            parents.push(handle);
        }
        Ok(Self {
            path,
            _parents: parents,
        })
    }

    pub(super) fn file_with_stamp(&self, name: &OsStr, create: bool) -> Result<(File, FileStamp)> {
        let file = OpenOptions::new()
            .read(!create)
            .write(create)
            .create_new(create)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(self.path.join(name))?;
        let size = check_entry(&file, false)?.len();
        Ok((file, FileStamp { size }))
    }

    pub(super) fn file_or_link(&self, name: &OsStr) -> Result<super::FileOrLink> {
        use super::FileOrLink;
        let path = self.path.join(name);
        // Pin the final entry as well while read_link resolves its name.
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .open(&path)?;
        if file.metadata()?.file_type().is_symlink() {
            let target = std::fs::read_link(path)?;
            return Ok(FileOrLink::Link(
                target.as_os_str().as_encoded_bytes().to_vec(),
            ));
        }
        check_entry(&file, false)?;
        Ok(FileOrLink::File(file))
    }

    pub(super) fn mkdir(&self, name: &OsStr) -> Result<()> {
        std::fs::create_dir(self.path.join(name))
    }

    pub(super) fn rename(&self, from: &OsStr, to: &OsStr) -> Result<()> {
        let file = OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES | DELETE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .open(self.path.join(from))?;
        check_entry(&file, false)?;
        if from == to {
            return Ok(());
        }
        rename_handle(&file, &self.path.join(to))
    }
}

// Rename exactly the handle checked above. FILE_RENAME_INFO has a variable
// UTF-16 tail and a byte count that excludes its terminating NUL.
fn rename_handle(file: &File, to: &Path) -> Result<()> {
    let name: Vec<u16> = to.as_os_str().encode_wide().collect();
    let bytes = std::mem::size_of_val(name.as_slice());
    let size = size_of::<FILE_RENAME_INFO>() + bytes;
    let capacity = u32::try_from(size).map_err(|_| super::invalid_path())?;
    // The zeroed header leaves both ReplaceIfExists and RootDirectory clear.
    const { assert!(align_of::<FILE_RENAME_INFO>() <= align_of::<usize>()) };
    let mut buf = vec![0usize; size.div_ceil(size_of::<usize>())];
    let info = buf.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    // SAFETY: buf is aligned for the header and includes space for the full
    // name plus the header's single WCHAR. Both pointers live through the call.
    let ok = unsafe {
        (*info).FileNameLength = bytes as u32;
        let dst = (&raw mut (*info).FileName).cast::<u16>();
        std::ptr::copy_nonoverlapping(name.as_ptr(), dst, name.len());
        SetFileInformationByHandle(file.as_raw_handle(), FileRenameInfo, info.cast(), capacity)
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
