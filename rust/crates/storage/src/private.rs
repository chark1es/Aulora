//! Files and directories only this user can open.
use crate::{Error, Result};
use std::{fs, path::Path};

/// Creates `dir` if needed and limits it to the current user.
pub(crate) fn directory(dir: &Path) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.recursive(true).create(dir)?;
    // A link could point the store somewhere others can read.
    if !dir.symlink_metadata()?.is_dir() {
        return Err(Error::Invalid("storage directory"));
    }
    restrict(dir, 0o700)
}

/// Opens or creates a file that is limited to the current user.
pub(crate) fn file(path: &Path) -> Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = options.open(path)?;
    #[cfg(unix)]
    restrict(path, 0o600)?;
    Ok(file)
}

/// Makes created, renamed and deleted names in `dir` durable.
pub(crate) fn sync_directory(dir: &Path) -> Result<()> {
    #[cfg(unix)]
    fs::File::open(dir)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}

#[cfg(unix)]
fn restrict(path: &Path, mode: u32) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    if fs::metadata(path)?.permissions().mode() & 0o777 != mode {
        fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    }
    Ok(())
}

/// Replaces inherited access with the owner and SYSTEM. New files inherit it.
#[cfg(windows)]
fn restrict(path: &Path, _mode: u32) -> Result<()> {
    use std::{io, os::windows::ffi::OsStrExt, ptr};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::{
            Authorization::{
                ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
                SE_FILE_OBJECT, SetNamedSecurityInfoW,
            },
            DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl,
            PROTECTED_DACL_SECURITY_INFORMATION,
        },
    };
    let wide = |text: &std::ffi::OsStr| text.encode_wide().chain([0]).collect::<Vec<u16>>();
    // OW is the owner of each file, SY the system account. P blocks inheritance.
    let rules = wide("D:P(A;OICI;FA;;;OW)(A;OICI;FA;;;SY)".as_ref());
    let path = wide(path.as_os_str());
    let mut descriptor = ptr::null_mut();
    // SAFETY: both strings are NUL-terminated and outlive the calls. Windows
    // allocates `descriptor`, `list` points into it, and it's freed once after
    // its last use.
    let status = unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            rules.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            ptr::null_mut(),
        ) == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        let (mut present, mut defaulted) = (0, 0);
        let mut list = ptr::null_mut();
        GetSecurityDescriptorDacl(descriptor, &mut present, &mut list, &mut defaulted);
        let status = if present == 0 || list.is_null() {
            // Never apply a null list, which would allow everyone.
            Err(Error::Storage("no access rules".into()))
        } else {
            Ok(SetNamedSecurityInfoW(
                path.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                list,
                ptr::null(),
            ))
        };
        LocalFree(descriptor);
        status?
    };
    if status == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(status.cast_signed()).into())
    }
}

#[cfg(not(any(unix, windows)))]
fn restrict(_path: &Path, _mode: u32) -> Result<()> {
    Ok(())
}
