//! A secret file in an administrator-provisioned directory on local NTFS.
//!
//! The layout an administrator provisions once is `<ProgramData>\<Vendor>\<Store>\<SID>`, with an anchor file
//! `<ProgramData>\<Vendor>\<Store>\<SID>.anchor` beside it. Every component is opened relative to the handle of the
//! one above it, so nothing in the chain follows a reparse point, and the owner and DACL are read from the open
//! handle, never from a path. A standard account may write into its own leaf directory but may not change, delete or
//! redirect anything that would let it reach another account's file.
//!
//! An app uses it through one entry point and never passes a path. The component names sit in the parameter, not in
//! this crate.
//!
//! Windows only; the crate is empty elsewhere. This is the only Linchpin crate that allows `unsafe`, and every block
//! says why it is sound.
#![cfg(windows)]
#![allow(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::ffi::c_void;
use std::fmt;
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

use windows_sys::Wdk::Foundation::OBJECT_ATTRIBUTES;
use windows_sys::Wdk::Storage::FileSystem::{
    FILE_CREATE, FILE_DIRECTORY_FILE, FILE_NON_DIRECTORY_FILE, FILE_OPEN, FILE_OPEN_IF, FILE_OPEN_REPARSE_POINT, FILE_RENAME_INFORMATION,
    FILE_SYNCHRONOUS_IO_NONALERT, FileFsDeviceInformation, FileRenameInformation, NtCreateFile, NtQueryVolumeInformationFile, NtSetInformationFile,
};
use windows_sys::Wdk::System::SystemServices::{FILE_FS_DEVICE_INFORMATION, FILE_REMOTE_DEVICE, FILE_REMOVABLE_MEDIA};
use windows_sys::Win32::Foundation::{
    GENERIC_READ, HANDLE, HLOCAL, LocalFree, NTSTATUS, OBJ_CASE_INSENSITIVE, OBJ_DONT_REPARSE, RtlNtStatusToDosError, STATUS_ACCESS_DENIED,
    STATUS_FILE_IS_A_DIRECTORY, STATUS_NO_SUCH_FILE, STATUS_NOT_A_DIRECTORY, STATUS_OBJECT_NAME_COLLISION, STATUS_OBJECT_NAME_NOT_FOUND,
    STATUS_OBJECT_PATH_NOT_FOUND, STATUS_REPARSE_POINT_ENCOUNTERED, STATUS_SHARING_VIOLATION, UNICODE_STRING,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, ConvertStringSidToSidW, GetSecurityInfo, SDDL_REVISION_1,
    SE_FILE_OBJECT,
};
use windows_sys::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};
use windows_sys::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, DACL_SECURITY_INFORMATION, GetAce, GetLengthSid, GetSecurityDescriptorControl, GetSecurityDescriptorDacl,
    GetSecurityDescriptorOwner, GetTokenInformation, INHERIT_ONLY_ACE, LookupAccountNameW, LookupAccountSidW, OWNER_SECURITY_INFORMATION,
    PSECURITY_DESCRIPTOR, PSID, SE_DACL_PROTECTED, SECURITY_DESCRIPTOR, SidTypeUser, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_TAG_INFO, FILE_DEVICE_DISK, FILE_ID_INFO, FILE_READ_ATTRIBUTES,
    FILE_SHARE_DELETE, FILE_SHARE_NONE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_STANDARD_INFO, FILE_WRITE_DATA, FileAttributeTagInfo, FileIdInfo,
    FileStandardInfo, FlushFileBuffers, GetFileInformationByHandleEx, GetVolumeInformationByHandleW, READ_CONTROL, SYNCHRONIZE,
};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;
use windows_sys::Win32::System::SystemServices::{ACCESS_ALLOWED_ACE_TYPE, ACCESS_DENIED_ACE_TYPE};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows_sys::Win32::UI::Shell::{FOLDERID_ProgramData, KF_FLAG_DEFAULT, SHGetKnownFolderPath};

/// A security identifier, held as its own bytes so it outlives the call that produced it.
///
/// Equality compares the bytes, so two SIDs naming the same account are equal. [`fmt::Debug`] and [`fmt::Display`]
/// print the `S-1-5-...` text.
#[derive(Clone, PartialEq, Eq)]
pub struct Sid(Vec<u8>);

impl Sid {
    /// Parses `text` as a SID string, e.g. `"S-1-5-21-1004336348-1177238915-682003330-1001"`.
    pub fn parse(text: &str) -> io::Result<Sid> {
        let text = to_wide(text);
        let mut raw: PSID = std::ptr::null_mut();
        // SAFETY: `text` is a null-terminated wide string that outlives the call. On success the API allocates the
        // SID with LocalAlloc and `raw` points at it; it is copied, then freed once just below.
        let ok = unsafe { ConvertStringSidToSidW(text.as_ptr(), &mut raw) };
        if ok == 0 || raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        let sid = Sid::copy_from(raw);
        // SAFETY: `raw` is the SID ConvertStringSidToSidW allocated, and `copy_from` has taken the bytes it holds.
        unsafe { LocalFree(raw as HLOCAL) };
        Ok(sid)
    }

    /// The SID of the local user or group account `name`, as `LookupAccountNameW` resolves it.
    ///
    /// Fails for anything but a user account, so a group name cannot be mistaken for a person.
    pub fn lookup_account(name: &str) -> io::Result<Sid> {
        let text = to_wide(name);
        let mut length = 0u32;
        let mut domain_length = 0u32;
        let mut kind = 0i32;
        // SAFETY: a null buffer asks only for the two sizes; the call writes them and `name`'s text outlives it.
        unsafe {
            LookupAccountNameW(
                std::ptr::null(),
                text.as_ptr(),
                std::ptr::null_mut(),
                &mut length,
                std::ptr::null_mut(),
                &mut domain_length,
                &mut kind,
            );
        }
        // A SID needs 4-byte alignment, which `Vec<u8>` does not promise: hold the bytes in `u32`s and view them.
        let mut sid = vec![0u32; (length as usize).div_ceil(4)];
        let mut domain = vec![0u16; domain_length as usize];
        // SAFETY: the two buffers are the sizes the previous call reported, `text` and `domain` outlive the call,
        // and `length`/`domain_length` start at those sizes so the API never writes past them.
        let ok = unsafe {
            LookupAccountNameW(
                std::ptr::null(),
                text.as_ptr(),
                sid.as_mut_ptr().cast(),
                &mut length,
                domain.as_mut_ptr(),
                &mut domain_length,
                &mut kind,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        if kind != SidTypeUser {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("`{name}` is not a user account")));
        }
        if sid.is_empty() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "the account has no SID"));
        }
        // SAFETY: the call wrote a well-formed SID into `sid`, whose 4-byte alignment a `u32` slice guarantees.
        Ok(Sid::copy_from(sid.as_mut_ptr().cast()))
    }

    /// The bytes of this SID in 4-byte-aligned storage, which the Windows SID APIs expect and `Vec<u8>` does not promise.
    fn aligned(&self) -> Vec<u32> {
        let mut words = vec![0u32; self.0.len().div_ceil(4)];
        // SAFETY: `words` holds at least `self.0.len()` bytes, the two buffers are distinct allocations, and `u8` has
        // no alignment or validity requirement.
        unsafe { std::ptr::copy_nonoverlapping(self.0.as_ptr(), words.as_mut_ptr().cast::<u8>(), self.0.len()) };
        words
    }

    /// Succeeds only when this SID names an existing user account on this machine, so a group, a well-known
    /// principal or a SID nobody holds cannot be provisioned by mistake.
    pub fn require_user(&self) -> io::Result<()> {
        let sid = self.aligned();
        let (mut name_length, mut domain_length, mut kind) = (0u32, 0u32, 0i32);
        // SAFETY: `sid` is an aligned copy of this SID; null buffers ask only for the two sizes, which the call
        // writes. Failing with ERROR_INSUFFICIENT_BUFFER is the expected answer, and any other failure shows below.
        unsafe {
            LookupAccountSidW(
                std::ptr::null(),
                sid.as_ptr() as PSID,
                std::ptr::null_mut(),
                &mut name_length,
                std::ptr::null_mut(),
                &mut domain_length,
                &mut kind,
            );
        }
        if name_length == 0 || domain_length == 0 {
            return Err(io::Error::new(io::ErrorKind::NotFound, format!("`{self}` is not an account on this machine")));
        }
        let mut name = vec![0u16; name_length as usize];
        let mut domain = vec![0u16; domain_length as usize];
        // SAFETY: both buffers have the lengths the previous call reported, `sid` is still the aligned copy, and
        // the length variables start at those sizes so the API never writes past either buffer.
        let ok = unsafe {
            LookupAccountSidW(
                std::ptr::null(),
                sid.as_ptr() as PSID,
                name.as_mut_ptr(),
                &mut name_length,
                domain.as_mut_ptr(),
                &mut domain_length,
                &mut kind,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        if kind != SidTypeUser {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("`{self}` is not a user account")));
        }
        Ok(())
    }

    /// The SID of the account the calling process runs as.
    pub fn current_user() -> io::Result<Sid> {
        let mut token: HANDLE = std::ptr::null_mut();
        // SAFETY: GetCurrentProcess is a pseudo-handle that is always valid; OpenProcessToken writes the opened
        // handle to `token`, and that handle is closed exactly once by the OwnedHandle below.
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `token` is the handle OpenProcessToken just opened with TOKEN_QUERY and it is not null.
        let token = unsafe { OwnedHandle::from_raw_handle(token) };
        let handle = token.as_raw_handle();
        let mut length = 0u32;
        // SAFETY: a null buffer asks only for the size of the information class, which the call writes to `length`;
        // failing with ERROR_INSUFFICIENT_BUFFER is the expected answer.
        unsafe { GetTokenInformation(handle, TokenUser, std::ptr::null_mut(), 0, &mut length) };
        // A TOKEN_USER holds a pointer, so it needs 8-byte alignment that `Vec<u8>` does not promise.
        let mut buffer = vec![0u64; (length as usize).div_ceil(8)];
        // SAFETY: `buffer` holds `length` bytes, the size the previous call reported, `handle` is the live token,
        // and the alignment of a `u64` slice covers a TOKEN_USER.
        if unsafe { GetTokenInformation(handle, TokenUser, buffer.as_mut_ptr().cast(), length, &mut length) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the call filled `buffer` with a TOKEN_USER whose user SID belongs to the token; the SID is copied
        // into a `Sid` and is read nowhere else.
        let user = unsafe { &*buffer.as_ptr().cast::<TOKEN_USER>() };
        if user.User.Sid.is_null() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "the process token names no user"));
        }
        // SAFETY: `user.User.Sid` points at the SID inside `buffer`, which outlives the copy.
        Ok(Sid::copy_from(user.User.Sid))
    }

    /// Copies the bytes of a valid SID `raw` points at.
    fn copy_from(raw: PSID) -> Sid {
        // SAFETY: `raw` points at a well-formed SID (the caller's contract: an API result or a field of a security
        // descriptor); GetLengthSid reads only its header.
        let length = unsafe { GetLengthSid(raw) } as usize;
        // SAFETY: the SID's byte length is exactly `length`, which GetLengthSid computes from that header, and the
        // bytes stay valid for the duration of the copy.
        Sid(unsafe { std::slice::from_raw_parts(raw as *const u8, length) }.to_vec())
    }

    /// The `S-1-5-...` text of these bytes, or a hexadecimal fallback for bytes that are not a SID.
    fn text(&self) -> String {
        let mut raw: *mut u16 = std::ptr::null_mut();
        let aligned = self.aligned();
        // SAFETY: `aligned` is a 4-byte-aligned copy of the bytes of a SID this module built, so the API reads a
        // well-formed header and writes a null-terminated string to `raw`, allocated with LocalAlloc and freed once
        // just below.
        let ok = unsafe { ConvertSidToStringSidW(aligned.as_ptr() as PSID, &mut raw) };
        if ok == 0 || raw.is_null() {
            return self.0.iter().map(|byte| format!("{byte:02x}")).collect();
        }
        // SAFETY: `raw` is the null-terminated string the API just allocated, and it stays valid until LocalFree.
        let text = unsafe { String::from_utf16_lossy(std::slice::from_raw_parts(raw, wide_len(raw))) };
        // SAFETY: `raw` was allocated by ConvertSidToStringSidW with LocalAlloc, and the text is already copied.
        unsafe { LocalFree(raw as HLOCAL) };
        text
    }
}

impl fmt::Display for Sid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text())
    }
}

impl fmt::Debug for Sid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Sid").field(&self.text()).finish()
    }
}

/// What went wrong while opening a directory of the chain or a file in it, and what to do about it.
///
/// The `component` or `name` is always the one the caller passed, so it names the part of the layout to look at.
#[derive(Debug)]
#[non_exhaustive]
pub enum DirError {
    /// A component of the chain does not exist, so the administrator has not provisioned it.
    NotFound {
        /// The component or file that is missing.
        component: String,
    },
    /// A component is a reparse point (a symlink, junction or mount point), which would redirect the chain.
    Reparse {
        /// The component that is a reparse point.
        component: String,
    },
    /// A component is owned by an account that cannot be trusted to have set its permissions.
    WrongOwner {
        /// The component with the untrusted owner.
        component: String,
    },
    /// The permissions let an account that is not an administrator change, delete or redirect the component.
    UnsafeAcl {
        /// The component with the unsafe permissions.
        component: String,
    },
    /// The chain is not on a local fixed NTFS volume.
    UnsupportedVolume,
    /// The anchor file does not match the directory it guards, so the layout may have been replaced.
    AnchorMismatch,
    /// A name that must not exist yet already did; nothing was changed.
    AlreadyExists {
        /// The name that already exists.
        name: String,
    },
    /// A file the caller expects to be a regular file is a directory, device or other object.
    NotRegularFile {
        /// The name that is not a regular file.
        name: String,
    },
    /// A Windows call failed before it changed anything on disk.
    Io(io::Error),
    /// The operation may or may not have taken effect on disk (flush or rename result unknown).
    Uncertain(io::Error),
}

impl fmt::Display for DirError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DirError::NotFound { component } => {
                write!(f, "`{component}` does not exist; an administrator must provision the directory")
            }
            DirError::Reparse { component } => {
                write!(f, "`{component}` is a symlink or junction; an administrator must remove it and provision a real directory")
            }
            DirError::WrongOwner { component } => write!(
                f,
                "`{component}` is owned by an account that is not SYSTEM, Administrators or TrustedInstaller; an \
                 administrator must take ownership back"
            ),
            DirError::UnsafeAcl { component } => write!(
                f,
                "the permissions of `{component}` let a standard account change, delete or redirect it; an \
                 administrator must reset them"
            ),
            DirError::UnsupportedVolume => f.write_str(
                "the directory is not on a local fixed NTFS volume, so the chain cannot be protected; it must sit \
                 under ProgramData on the system drive",
            ),
            DirError::AnchorMismatch => f.write_str(
                "the anchor file does not match the directory it guards; an administrator must provision the layout \
                 again",
            ),
            DirError::AlreadyExists { name } => {
                write!(f, "`{name}` already exists; choose a name that is not taken, or remove it first")
            }
            DirError::NotRegularFile { name } => {
                write!(f, "`{name}` is not a regular file; remove it and write the file again")
            }
            DirError::Io(error) => write!(f, "a Windows call failed: {error}"),
            DirError::Uncertain(error) => write!(f, "the change may or may not have taken effect on disk, so the file must be checked: {error}"),
        }
    }
}

impl std::error::Error for DirError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            DirError::Io(error) | DirError::Uncertain(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for DirError {
    fn from(error: io::Error) -> DirError {
        DirError::Io(error)
    }
}

/// Which directory a permission check applies to.
pub enum Policy {
    /// A directory only an administrator may write: the accounts below it may read it and walk through it, and
    /// nothing may replace or redirect it.
    Ancestor,
    /// A leaf directory one standard account owns the use of: it may read and write inside it, but it may not change
    /// its permissions, take ownership, delete it or redirect it.
    Leaf {
        /// The account the leaf is for.
        user: Sid,
    },
}

/// Which file a permission check applies to.
pub enum FileExpect {
    /// The file holds one account's secret: only that account and the trusted accounts may reach it, and nobody may
    /// be able to replace it.
    PrivateTo(Sid),
    /// The file is read by the administrator and also read (only) by this account, e.g. an anchor file.
    AdminOwnedReadableBy(Sid),
}

/// The volume and file a handle names, which no two files share at the same time.
///
/// Records what the file was at the moment it was opened, so a later comparison catches a file that was swapped for
/// another one.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FileIdentity {
    /// The serial number of the volume the file is on.
    pub volume_serial: u64,
    /// The 128-bit file identifier the volume gives the file.
    pub file_id: [u8; 16],
}

/// The owner and DACL of a security descriptor, parsed into plain data.
///
/// The checks read only this, so they can be exercised against a descriptor built from SDDL text without a file.
pub struct Descriptor {
    owner: Sid,
    /// `None` when the descriptor has no DACL or a NULL DACL, which gives every account full access.
    dacl: Option<Dacl>,
}

/// A parsed DACL.
struct Dacl {
    /// Whether the ACL is protected, i.e. does not inherit ACEs from its parent.
    protected: bool,
    /// Whether an ACE had a type these checks do not understand, e.g. an object or callback ACE.
    unusual_ace: bool,
    entries: Vec<Ace>,
}

/// A parsed access-control entry that grants or denies to one SID.
struct Ace {
    /// `true` for an allowed ACE, `false` for a denied one.
    allowed: bool,
    /// Whether the ACE applies only to children, not to the object itself.
    inherit_only: bool,
    mask: u32,
    sid: Sid,
}

impl Descriptor {
    /// Parses the security descriptor text `sddl` into its owner and DACL.
    ///
    /// Fails when the text is not valid SDDL.
    pub fn from_sddl(sddl: &str) -> io::Result<Descriptor> {
        let text = to_wide(sddl);
        let mut raw: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        let mut size = 0u32;
        // SAFETY: `text` is a null-terminated wide string that outlives the call; on success the API allocates a
        // self-relative descriptor with LocalAlloc and writes its size to `size`.
        let ok = unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(text.as_ptr(), SDDL_REVISION_1, &mut raw, &mut size) };
        if ok == 0 || raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        let parsed = Descriptor::parse(raw);
        // SAFETY: `raw` is the descriptor the API allocated, parsed into owned data above, and freed exactly once.
        unsafe { LocalFree(raw as HLOCAL) };
        parsed.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "the security descriptor cannot be read"))
    }

    /// Reads the owner and DACL of the self-relative descriptor `raw`.
    fn parse(raw: PSECURITY_DESCRIPTOR) -> Option<Descriptor> {
        let mut owner: PSID = std::ptr::null_mut();
        let mut defaulted = 0;
        // SAFETY: `raw` is a valid security descriptor (the caller's contract) that outlives the call; the API only
        // reads it and writes the owner it points at.
        if unsafe { GetSecurityDescriptorOwner(raw, &mut owner, &mut defaulted) } == 0 || owner.is_null() {
            return None;
        }
        // SAFETY: as above; the owner SID belongs to `raw` and is copied before `raw` is freed.
        let owner = Sid::copy_from(owner);
        let mut control = 0u16;
        let mut revision = 0u32;
        // SAFETY: as above; the call writes the control word and revision of `raw`.
        if unsafe { GetSecurityDescriptorControl(raw, &mut control, &mut revision) } == 0 {
            return None;
        }
        let mut present = 0;
        let mut dacl: *mut ACL = std::ptr::null_mut();
        let mut acl_defaulted = 0;
        // SAFETY: as above; the call writes whether `raw` has a DACL and, if so, the ACL inside it.
        if unsafe { GetSecurityDescriptorDacl(raw, &mut present, &mut dacl, &mut acl_defaulted) } == 0 {
            return None;
        }
        if present == 0 || dacl.is_null() {
            return Some(Descriptor { owner, dacl: None });
        }
        // SAFETY: `dacl` is the ACL inside `raw`, which outlives the call, and the API validates its revision.
        let count = unsafe { (*dacl).AceCount };
        let mut entries = Vec::with_capacity(count as usize);
        let mut unusual_ace = false;
        for index in 0..u32::from(count) {
            let mut ace: *mut c_void = std::ptr::null_mut();
            // SAFETY: `dacl` is the ACL just read and `index` is below its ACE count; the call points `ace` at the
            // ACE, which belongs to `dacl` and outlives this loop.
            if unsafe { GetAce(dacl, index, &mut ace) } == 0 || ace.is_null() {
                return None;
            }
            // SAFETY: `ace` points at an ACE that begins with an ACE_HEADER, which is written before any of it is
            // read; the header is plain data with no padding surprises.
            let header = unsafe { *ace.cast::<ACE_HEADER>() };
            let allowed = match u32::from(header.AceType) {
                ACCESS_ALLOWED_ACE_TYPE => true,
                ACCESS_DENIED_ACE_TYPE => false,
                // An object, callback or audit ACE grants a right these checks cannot reason about.
                _ => {
                    unusual_ace = true;
                    continue;
                }
            };
            // SAFETY: an allowed and a denied ACE have the same layout of header, mask and inline SID, and the
            // header said this one is one of the two; `ace` is aligned for its `u32` fields.
            let body = unsafe { &*ace.cast::<ACCESS_ALLOWED_ACE>() };
            // SAFETY: `SidStart` is the first byte of the SID inside the ACE, which is well-formed and belongs to
            // `dacl` for the life of the call.
            let sid = Sid::copy_from(std::ptr::addr_of!(body.SidStart).cast_mut().cast());
            entries.push(Ace { allowed, inherit_only: u32::from(header.AceFlags) & INHERIT_ONLY_ACE != 0, mask: body.Mask, sid });
        }
        Some(Descriptor { owner, dacl: Some(Dacl { protected: control & SE_DACL_PROTECTED != 0, unusual_ace, entries }) })
    }

    /// Whether the owner is one of the trusted accounts.
    fn owner_is_trusted(&self) -> bool {
        is_trusted(&self.owner)
    }

    /// Whether the owner is SYSTEM or BUILTIN\Administrators.
    fn owner_is_administrator(&self) -> bool {
        is_nt_sid(&self.owner, &SYSTEM) || is_nt_sid(&self.owner, &ADMINISTRATORS)
    }
}

impl Policy {
    /// Whether `descriptor`'s owner and DACL meet this policy.
    pub fn is_met_by(&self, descriptor: &Descriptor) -> bool {
        match self {
            Policy::Ancestor => descriptor.owner_is_trusted() && descriptor.dacl.as_ref().is_some_and(Dacl::allows_ancestor),
            Policy::Leaf { user } => descriptor.owner_is_administrator() && descriptor.dacl.as_ref().is_some_and(|dacl| dacl.allows_leaf(user)),
        }
    }
}

impl FileExpect {
    /// Whether `descriptor`'s owner and DACL meet this expectation.
    pub fn is_met_by(&self, descriptor: &Descriptor) -> bool {
        match self {
            FileExpect::PrivateTo(user) => {
                (descriptor.owner_is_administrator() || &descriptor.owner == user)
                    && descriptor.dacl.as_ref().is_some_and(|dacl| dacl.allows_private_file(user))
            }
            FileExpect::AdminOwnedReadableBy(reader) => {
                descriptor.owner_is_administrator() && descriptor.dacl.as_ref().is_some_and(|dacl| dacl.allows_admin_readable(reader))
            }
        }
    }
}

impl Dacl {
    /// An ancestor directory lets every other account read and walk it, but never change its permissions, delete it,
    /// take it over or redirect it. An ACE that inherits only to children does not apply to the directory itself.
    fn allows_ancestor(&self) -> bool {
        !self.unusual_ace
            && self.entries.iter().all(|ace| !ace.allowed || ace.inherit_only || is_trusted(&ace.sid) || ace.mask & ANCESTOR_FORBIDDEN == 0)
    }

    /// A leaf directory is protected, names only the trusted accounts and its own user, and gives that user no way
    /// to change the permissions, take ownership or delete it. A denied ACE grants nothing, so only the masks of the
    /// ACEs that allow are read.
    fn allows_leaf(&self, user: &Sid) -> bool {
        self.protected
            && !self.unusual_ace
            && self.entries.iter().all(|ace| {
                if is_trusted(&ace.sid) {
                    true
                } else if &ace.sid == user {
                    !ace.allowed || ace.mask & OWNER_FORBIDDEN == 0
                } else {
                    false
                }
            })
    }

    /// A private file is protected and names only its user and the trusted accounts; its user keeps full control.
    fn allows_private_file(&self, user: &Sid) -> bool {
        self.protected && !self.unusual_ace && self.entries.iter().all(|ace| is_trusted(&ace.sid) || &ace.sid == user)
    }

    /// An admin-readable file is protected, owned by an administrator, and gives its reader no write, delete, DACL
    /// or ownership right; a denied ACE grants nothing.
    fn allows_admin_readable(&self, reader: &Sid) -> bool {
        self.protected
            && !self.unusual_ace
            && self.entries.iter().all(|ace| {
                if is_trusted(&ace.sid) {
                    true
                } else if &ace.sid == reader {
                    !ace.allowed || ace.mask & READER_FORBIDDEN == 0
                } else {
                    false
                }
            })
    }
}

/// SYSTEM, BUILTIN\Administrators and TrustedInstaller, the accounts an administrator can rely on.
const SYSTEM: [u32; 1] = [18];
const ADMINISTRATORS: [u32; 2] = [32, 544];
const TRUSTED_INSTALLER: [u32; 6] = [80, 956008885, 3418522649, 1831038044, 1853292631, 2271478464];

/// Whether `sid` names one of the trusted accounts.
fn is_trusted(sid: &Sid) -> bool {
    is_nt_sid(sid, &SYSTEM) || is_nt_sid(sid, &ADMINISTRATORS) || is_nt_sid(sid, &TRUSTED_INSTALLER)
}

/// Whether `sid`'s bytes are exactly `S-1-5-<sub>...` with the sub-authorities `subs`.
fn is_nt_sid(sid: &Sid, subs: &[u32]) -> bool {
    let bytes = &sid.0;
    if bytes.len() != 8 + subs.len() * 4 || bytes[..8] != [1, subs.len() as u8, 0, 0, 0, 0, 0, 5] {
        return false;
    }
    subs.iter().enumerate().all(|(index, sub)| {
        let at = 8 + index * 4;
        bytes[at..at + 4] == sub.to_le_bytes()
    })
}

// The rights that let a standard account take over, delete or redirect what it is given, and so may never be granted
// to a principal that is not trusted. The values are the file-access masks of Windows.
const DELETE: u32 = 0x0001_0000;
const WRITE_DAC: u32 = 0x0004_0000;
const WRITE_OWNER: u32 = 0x0008_0000;
const FILE_DELETE_CHILD: u32 = 0x0040;
const GENERIC_ALL: u32 = 0x1000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;

/// On an ancestor directory, any of these in a non-trusted ACE would let that account replace or redirect the chain.
const ANCESTOR_FORBIDDEN: u32 = DELETE | WRITE_DAC | WRITE_OWNER | FILE_DELETE_CHILD | GENERIC_ALL | GENERIC_WRITE;
/// On the leaf of a standard user: full data access is fine, taking the directory over is not.
const OWNER_FORBIDDEN: u32 = DELETE | WRITE_DAC | WRITE_OWNER | GENERIC_ALL;
/// On a file the reader may only read.
const READER_FORBIDDEN: u32 =
    DELETE | WRITE_DAC | WRITE_OWNER | GENERIC_ALL | GENERIC_WRITE | FILE_WRITE_DATA | FILE_APPEND_DATA | FILE_WRITE_EA | FILE_WRITE_ATTRIBUTES;
const FILE_APPEND_DATA: u32 = 0x0004;
const FILE_WRITE_EA: u32 = 0x0010;
const FILE_WRITE_ATTRIBUTES: u32 = 0x0100;

/// Whether `name` may be used as one component of the chain.
///
/// A component names exactly one child: it is not empty, not `.` or `..`, holds no fragment of a path and no data
/// stream separator, so it cannot walk up or sideways out of its parent. It is also no longer than an NTFS component
/// (255 UTF-16 code units), which keeps its byte length far below the 16-bit limit of a native string: a longer name
/// would wrap that length and open a prefix of itself.
pub fn component_is_valid(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['\\', '/', ':', '\0']) && name.encode_utf16().count() <= MAX_COMPONENT_UNITS
}

/// The longest component NTFS accepts, in UTF-16 code units.
const MAX_COMPONENT_UNITS: usize = 255;

/// The SDDL text of a `Policy::Ancestor` directory: SYSTEM and Administrators have full control inherited by
/// children; `user` may traverse, list and read, but not change the permissions, own it or delete it.
pub fn ancestor_sddl(user: &Sid) -> String {
    format!("O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;;0x1200a9;;;{user})")
}

/// The SDDL text of a `Policy::Leaf` directory for `user`: SYSTEM and Administrators have full control inherited by
/// children; `user` may read and write inside the directory, but not change its permissions, own it or delete it.
pub fn leaf_sddl(user: &Sid) -> String {
    format!("O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;;0x1201bf;;;{user})")
}

/// The SDDL text of a private file for `user`: only `user` and the trusted accounts may reach it, and it is owned by
/// `user`, the only owner a standard account is allowed to set.
pub fn private_file_sddl(user: &Sid) -> String {
    format!("O:{user}D:P(A;;FA;;;{user})(A;;FA;;;SY)(A;;FA;;;BA)")
}

/// The SDDL text of an anchor file read by `reader`: SYSTEM and Administrators have full control, `reader` may only
/// read.
pub fn admin_readable_sddl(reader: &Sid) -> String {
    format!("O:BAD:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;FR;;;{reader})")
}

// ── VerifiedDir ───────────────────────────────────────────────────────────────────────────────────

/// An open handle to a directory whose owner, DACL and ancestry up to the volume root have all been
/// verified. No code outside this module can construct one.
pub struct VerifiedDir {
    handle: OwnedHandle,
}

/// An inter-process exclusive lock held as long as this guard is live.
pub struct DirLock {
    _handle: OwnedHandle,
}

// ── NtCreateFile helpers ──────────────────────────────────────────────────────────────────────────

/// Converts an NTSTATUS to an `io::Error` using `RtlNtStatusToDosError`.
fn nt_to_io(status: NTSTATUS) -> io::Error {
    // SAFETY: RtlNtStatusToDosError is a pure NT-to-Win32 mapping with no side effects.
    let win32 = unsafe { RtlNtStatusToDosError(status) };
    io::Error::from_raw_os_error(win32 as i32)
}

/// Builds an `OBJECT_ATTRIBUTES` with no security descriptor, pointing at `name_str`.
///
/// `name_buf` holds the `UNICODE_STRING` buffer that `OBJECT_ATTRIBUTES.ObjectName` references;
/// `wide` holds the UTF-16 characters. All three must outlive the call that uses the result.
fn make_object_attrs(
    root: HANDLE,
    name_str: &mut UNICODE_STRING,
    wide: &[u16],
    attributes: u32,
    sec_desc: *const SECURITY_DESCRIPTOR,
) -> OBJECT_ATTRIBUTES {
    // Every caller passes a component that `component_is_valid` bounded to 255 units, or the short drive-root path.
    let byte_len = (wide.len() * 2) as u16;
    name_str.Length = byte_len;
    name_str.MaximumLength = byte_len;
    // SAFETY: `wide` outlives the OBJECT_ATTRIBUTES that holds this pointer, as the caller guarantees.
    name_str.Buffer = wide.as_ptr().cast_mut();
    OBJECT_ATTRIBUTES {
        Length: core::mem::size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: root,
        ObjectName: name_str as *const UNICODE_STRING,
        Attributes: attributes,
        SecurityDescriptor: sec_desc,
        SecurityQualityOfService: core::ptr::null(),
    }
}

/// Opens a directory **without** following reparse points, relative to `root_handle` (or absolute
/// when that is null). The returned handle has `SYNCHRONIZE | READ_CONTROL | GENERIC_READ` and
/// directory read-only access; it does NOT have `FILE_WRITE_DATA` (directory flush needs that via
/// a separate open in `publish_no_replace`).
fn open_dir_handle(root_handle: HANDLE, component: &[u16]) -> Result<OwnedHandle, NTSTATUS> {
    let mut iosb = IO_STATUS_BLOCK::default();
    let mut handle: HANDLE = core::ptr::null_mut();
    let mut name_str = UNICODE_STRING { Length: 0, MaximumLength: 0, Buffer: core::ptr::null_mut() };
    let oa = make_object_attrs(root_handle, &mut name_str, component, OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE, core::ptr::null());
    // SAFETY: `oa` points at `name_str` and the name buffer, which outlive the call; `handle` and `iosb` are valid for writes, and the extended-attribute buffer is null with length 0.
    let status = unsafe {
        NtCreateFile(
            &mut handle,
            // GENERIC_READ for directory enumeration; SYNCHRONIZE for synchronous I/O.
            GENERIC_READ | SYNCHRONIZE | READ_CONTROL,
            &oa,
            &mut iosb,
            core::ptr::null(),
            0, // no file attributes
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            FILE_OPEN,
            FILE_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
            core::ptr::null(),
            0,
        )
    };
    if status < 0 {
        return Err(status);
    }
    // SAFETY: NtCreateFile wrote a valid kernel handle to `handle` on success.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

/// Opens or creates a **file** (not a directory) relative to `root_handle`.
fn open_or_create_file_handle(
    root_handle: HANDLE,
    name: &[u16],
    access: u32,
    share: u32,
    disposition: u32,
    options: u32,
    sec_desc: *const SECURITY_DESCRIPTOR,
) -> Result<OwnedHandle, NTSTATUS> {
    let mut iosb = IO_STATUS_BLOCK::default();
    let mut handle: HANDLE = core::ptr::null_mut();
    let mut name_str = UNICODE_STRING { Length: 0, MaximumLength: 0, Buffer: core::ptr::null_mut() };
    let oa = make_object_attrs(root_handle, &mut name_str, name, OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE, sec_desc);
    // SAFETY: `oa` points at `name_str` and the name buffer, which outlive the call; `handle` and `iosb` are valid for writes, and the extended-attribute buffer is null with length 0.
    let status = unsafe {
        NtCreateFile(
            &mut handle,
            access,
            &oa,
            &mut iosb,
            core::ptr::null(),
            0,
            share,
            disposition,
            options | FILE_NON_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
            core::ptr::null(),
            0,
        )
    };
    if status < 0 {
        return Err(status);
    }
    // SAFETY: NtCreateFile wrote a valid kernel handle to `handle` on success.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

/// Reads the security descriptor for `handle` via `GetSecurityInfo` and parses it.
fn read_descriptor(handle: HANDLE, component: &str) -> Result<Descriptor, DirError> {
    let mut owner: PSID = core::ptr::null_mut();
    let mut dacl: *mut windows_sys::Win32::Security::ACL = core::ptr::null_mut();
    let mut raw: PSECURITY_DESCRIPTOR = core::ptr::null_mut();
    // SAFETY: GetSecurityInfo reads from `handle` only; on success it allocates a self-relative
    // descriptor with LocalAlloc, writing its address to `raw`, and also sets `owner`/`dacl` to
    // pointers into that allocation.  We free `raw` with LocalFree after parsing.
    let err = unsafe {
        GetSecurityInfo(
            handle,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            core::ptr::null_mut(),
            &mut dacl,
            core::ptr::null_mut(),
            &mut raw,
        )
    };
    if err != 0 {
        return Err(DirError::Io(io::Error::from_raw_os_error(err as i32)));
    }
    let parsed = Descriptor::parse(raw);
    // SAFETY: `raw` is the descriptor GetSecurityInfo allocated; we have finished parsing it.
    unsafe { LocalFree(raw as HLOCAL) };
    parsed.ok_or_else(|| DirError::UnsafeAcl { component: component.to_owned() })
}

/// Verifies a directory handle: not a reparse point, correct policy, correct owner/DACL.
fn verify_dir(handle: &OwnedHandle, component: &str, policy: &Policy) -> Result<(), DirError> {
    let raw = handle.as_raw_handle();
    // Check for reparse point and confirm it is a directory.
    // SAFETY: zeroed is valid for this plain C struct (no invariants on its fields).
    let mut tag_info: FILE_ATTRIBUTE_TAG_INFO = unsafe { core::mem::zeroed() };
    // SAFETY: the handle is live, and the buffer is the zeroed struct that matches the information class, passed with its exact size.
    if unsafe {
        GetFileInformationByHandleEx(
            raw,
            FileAttributeTagInfo,
            &raw mut tag_info as *mut c_void,
            core::mem::size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
        )
    } == 0
    {
        return Err(DirError::Io(io::Error::last_os_error()));
    }
    if tag_info.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(DirError::Reparse { component: component.to_owned() });
    }
    if tag_info.FileAttributes & FILE_ATTRIBUTE_DIRECTORY == 0 {
        return Err(DirError::NotRegularFile { name: component.to_owned() });
    }
    let descriptor = read_descriptor(raw, component)?;
    if !policy.is_met_by(&descriptor) {
        // Name the owner when that is what failed, because the fix differs from a permissions fix.
        match policy {
            Policy::Ancestor if !descriptor.owner_is_trusted() => {
                return Err(DirError::WrongOwner { component: component.to_owned() });
            }
            Policy::Leaf { .. } if !descriptor.owner_is_administrator() => {
                return Err(DirError::WrongOwner { component: component.to_owned() });
            }
            _ => {}
        }
        return Err(DirError::UnsafeAcl { component: component.to_owned() });
    }
    Ok(())
}

// ── open_trusted_chain ────────────────────────────────────────────────────────────────────────────

/// Opens the drive root for ProgramData's volume as an absolute NT path, verifies NTFS + local.
fn open_volume_root() -> Result<OwnedHandle, DirError> {
    // Resolve FOLDERID_ProgramData to get the drive letter.
    let mut path_ptr: windows_sys::core::PWSTR = core::ptr::null_mut();
    // SAFETY: SHGetKnownFolderPath allocates the path with CoTaskMemAlloc; we free it with
    // CoTaskMemFree after extracting the drive letter.
    let hr = unsafe { SHGetKnownFolderPath(&FOLDERID_ProgramData, KF_FLAG_DEFAULT as u32, core::ptr::null_mut(), &mut path_ptr) };
    if hr < 0 || path_ptr.is_null() {
        return Err(DirError::Io(io::Error::from_raw_os_error(hr)));
    }
    // Read the drive letter and the colon after it (`C:\ProgramData`). A path that does not start that way (a UNC or
    // `\\?\` path) is not a local drive this module can anchor.
    // SAFETY: SHGetKnownFolderPath returned a non-null, null-terminated string; the second character is read only
    // when the first is not its terminator.
    let (drive_letter, colon) = unsafe {
        let first = *path_ptr;
        (first, if first == 0 { 0 } else { *path_ptr.add(1) })
    };
    // SAFETY: `path_ptr` was allocated by CoTaskMemAlloc inside SHGetKnownFolderPath and is freed exactly once.
    unsafe { CoTaskMemFree(path_ptr as *const c_void) };
    if !u8::try_from(drive_letter).is_ok_and(|letter| letter.is_ascii_alphabetic()) || colon != u16::from(b':') {
        return Err(DirError::UnsupportedVolume);
    }

    // Build the NT global device path: \GLOBAL??\X:\ (no drive substitution).
    // The path must be: \GLOBAL??\<letter>:\
    // As a wide string (without null terminator passed to UNICODE_STRING):
    //   \ G L O B A L ? ? \ X : \
    let path: Vec<u16> = [
        b'\\' as u16,
        b'G' as u16,
        b'L' as u16,
        b'O' as u16,
        b'B' as u16,
        b'A' as u16,
        b'L' as u16,
        b'?' as u16,
        b'?' as u16,
        b'\\' as u16,
        drive_letter,
        b':' as u16,
        b'\\' as u16,
    ]
    .into();

    let mut iosb = IO_STATUS_BLOCK::default();
    let mut handle: HANDLE = core::ptr::null_mut();
    let mut name_str = UNICODE_STRING { Length: 0, MaximumLength: 0, Buffer: core::ptr::null_mut() };
    let oa = make_object_attrs(
        core::ptr::null_mut(), // absolute path
        &mut name_str,
        &path,
        // `\GLOBAL??\X:` is itself an object-manager symbolic link to the volume device. Some Windows builds refuse
        // it under OBJ_DONT_REPARSE (os error 4395), so the drive-letter link is followed here and only here.
        // FILE_OPEN_REPARSE_POINT below still stops a file-system reparse point on the root, and the handle is
        // checked as NTFS, local and fixed. Every later component keeps OBJ_DONT_REPARSE.
        OBJ_CASE_INSENSITIVE,
        core::ptr::null(),
    );
    // SAFETY: `oa` and `iosb` live for the duration of the call; we open with minimal rights.
    let status = unsafe {
        NtCreateFile(
            &mut handle,
            SYNCHRONIZE | READ_CONTROL | FILE_READ_ATTRIBUTES,
            &oa,
            &mut iosb,
            core::ptr::null(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            FILE_OPEN,
            FILE_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
            core::ptr::null(),
            0,
        )
    };
    if status < 0 {
        return Err(DirError::Io(nt_to_io(status)));
    }
    // SAFETY: NtCreateFile wrote a valid kernel handle on success.
    let handle = unsafe { OwnedHandle::from_raw_handle(handle) };

    // Verify NTFS.
    let mut name_buf = [0u16; 16];
    // SAFETY: the handle is live, `name_buf` is valid for the length passed, and every other output pointer is null, which the API allows.
    if unsafe {
        GetVolumeInformationByHandleW(
            handle.as_raw_handle(),
            core::ptr::null_mut(),
            0, // no volume name
            core::ptr::null_mut(),
            core::ptr::null_mut(),
            core::ptr::null_mut(),
            name_buf.as_mut_ptr(),
            name_buf.len() as u32,
        )
    } == 0
    {
        return Err(DirError::Io(io::Error::last_os_error()));
    }
    // "NTFS\0" in UTF-16
    let ntfs: [u16; 4] = [b'N' as u16, b'T' as u16, b'F' as u16, b'S' as u16];
    if name_buf[..ntfs.len()] != ntfs || name_buf[ntfs.len()] != 0 {
        return Err(DirError::UnsupportedVolume);
    }

    // Verify not remote, not removable, device type = disk.
    // SAFETY: zeroed is valid for FILE_FS_DEVICE_INFORMATION (plain C struct).
    let mut dev_info: FILE_FS_DEVICE_INFORMATION = unsafe { core::mem::zeroed() };
    let mut iosb2 = IO_STATUS_BLOCK::default();
    // SAFETY: the handle is live, and `dev_info` and `iosb2` are valid for writes, with the exact size of the struct for the information class.
    let status2 = unsafe {
        NtQueryVolumeInformationFile(
            handle.as_raw_handle(),
            &mut iosb2,
            &raw mut dev_info as *mut c_void,
            core::mem::size_of::<FILE_FS_DEVICE_INFORMATION>() as u32,
            FileFsDeviceInformation,
        )
    };
    if status2 < 0 {
        return Err(DirError::Io(nt_to_io(status2)));
    }
    if dev_info.DeviceType != FILE_DEVICE_DISK
        || dev_info.Characteristics & FILE_REMOTE_DEVICE != 0
        || dev_info.Characteristics & FILE_REMOVABLE_MEDIA != 0
    {
        return Err(DirError::UnsupportedVolume);
    }

    Ok(handle)
}

/// Opens the directory chain starting from the ProgramData volume root.
///
/// Every component is opened relative to the previous, following no reparse points, and each
/// directory's owner and DACL are checked against [`Policy::Ancestor`] until the last component.
/// The last component is also checked as `Policy::Ancestor` (the provisioner sets that for the
/// whole chain; the caller narrows it with `open_dir`).
pub fn open_trusted_chain(components: &[&str]) -> Result<VerifiedDir, DirError> {
    if components.is_empty() {
        return Err(DirError::Io(io::Error::new(io::ErrorKind::InvalidInput, "component list is empty")));
    }
    for c in components {
        if !component_is_valid(c) {
            return Err(DirError::Io(io::Error::new(io::ErrorKind::InvalidInput, format!("component name `{c}` is not valid"))));
        }
    }

    let root = open_volume_root()?;
    // The drive root is the first ancestor: an account that could rename or re-permission it could redirect the chain.
    verify_dir(&root, "the drive root", &Policy::Ancestor)?;
    let mut current = root;

    for component in components {
        let wide: Vec<u16> = component.encode_utf16().collect(); // no null terminator for UNICODE_STRING
        let next = open_dir_handle(current.as_raw_handle(), &wide).map_err(|s| open_error(s, component))?;
        verify_dir(&next, component, &Policy::Ancestor)?;
        current = next;
    }

    Ok(VerifiedDir { handle: current })
}

/// The error for a failed open of `name`: what the status says about the component, or the raw Windows error.
fn open_error(status: NTSTATUS, name: &str) -> DirError {
    if is_not_found_status(status) {
        DirError::NotFound { component: name.to_owned() }
    } else if status == STATUS_REPARSE_POINT_ENCOUNTERED {
        DirError::Reparse { component: name.to_owned() }
    } else if status == STATUS_ACCESS_DENIED {
        // An account that may not even open a component of its own chain is looking at something an administrator or
        // another account made: a link, or a folder with the wrong owner or permissions. Name it, never "unexpected".
        DirError::UnsafeAcl { component: name.to_owned() }
    } else if status == STATUS_NOT_A_DIRECTORY || status == STATUS_FILE_IS_A_DIRECTORY {
        DirError::NotRegularFile { name: name.to_owned() }
    } else {
        DirError::Io(nt_to_io(status))
    }
}

/// True for NTSTATUS codes that mean "not found".
fn is_not_found_status(s: NTSTATUS) -> bool {
    s == STATUS_NO_SUCH_FILE || s == STATUS_OBJECT_NAME_NOT_FOUND || s == STATUS_OBJECT_PATH_NOT_FOUND
}

// ── VerifiedDir methods ───────────────────────────────────────────────────────────────────────────

impl VerifiedDir {
    /// Opens an existing child directory, checking its owner and DACL against `policy`.
    pub fn open_dir(&self, name: &str, policy: &Policy) -> Result<VerifiedDir, DirError> {
        if !component_is_valid(name) {
            return Err(DirError::Io(io::Error::new(io::ErrorKind::InvalidInput, format!("name `{name}` is not valid"))));
        }
        let wide: Vec<u16> = name.encode_utf16().collect();
        let handle = open_dir_handle(self.handle.as_raw_handle(), &wide).map_err(|s| open_error(s, name))?;
        verify_dir(&handle, name, policy)?;
        Ok(VerifiedDir { handle })
    }

    /// Returns the volume serial number and 128-bit file ID for this directory.
    pub fn identity(&self) -> Result<FileIdentity, DirError> {
        // SAFETY: zeroed is valid for FILE_ID_INFO (plain C struct, all fields numeric).
        let mut info: FILE_ID_INFO = unsafe { core::mem::zeroed() };
        // SAFETY: the handle is live, and the buffer is the zeroed struct that matches the information class, passed with its exact size.
        if unsafe {
            GetFileInformationByHandleEx(
                self.handle.as_raw_handle(),
                FileIdInfo,
                &raw mut info as *mut c_void,
                core::mem::size_of::<FILE_ID_INFO>() as u32,
            )
        } == 0
        {
            return Err(DirError::Io(io::Error::last_os_error()));
        }
        Ok(FileIdentity { volume_serial: info.VolumeSerialNumber, file_id: info.FileId.Identifier })
    }

    /// Creates a new child directory with a protected DACL (Administrators owner, specific ACL).
    ///
    /// Uses [`Policy`] to build the SDDL; fails with [`DirError::AlreadyExists`] if present.
    pub fn create_dir_protected(&self, name: &str, policy: &Policy) -> Result<VerifiedDir, DirError> {
        if !component_is_valid(name) {
            return Err(DirError::Io(io::Error::new(io::ErrorKind::InvalidInput, format!("name `{name}` is not valid"))));
        }
        let sddl = match policy {
            // `Policy::Ancestor` names no account, so BUILTIN\Users gets traverse, list and read attributes.
            Policy::Ancestor => "O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;;0x1200a9;;;BU)".to_owned(),
            Policy::Leaf { user } => leaf_sddl(user),
        };
        let sec_desc = build_security_descriptor(&sddl)?;
        let wide: Vec<u16> = name.encode_utf16().collect();
        let mut iosb = IO_STATUS_BLOCK::default();
        let mut handle: HANDLE = core::ptr::null_mut();
        let mut name_str = UNICODE_STRING { Length: 0, MaximumLength: 0, Buffer: core::ptr::null_mut() };
        let oa = make_object_attrs(self.handle.as_raw_handle(), &mut name_str, &wide, OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE, sec_desc);
        // SAFETY: `oa` points at `name_str` and the name buffer, which outlive the call; `handle` and `iosb` are valid for writes, and the extended-attribute buffer is null with length 0.
        let status = unsafe {
            NtCreateFile(
                &mut handle,
                GENERIC_READ | SYNCHRONIZE | READ_CONTROL,
                &oa,
                &mut iosb,
                core::ptr::null(),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                FILE_CREATE,
                FILE_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
                core::ptr::null(),
                0,
            )
        };
        // SAFETY: `sec_desc` was allocated by ConvertStringSecurityDescriptorToSecurityDescriptorW.
        unsafe { LocalFree(sec_desc as HLOCAL) };
        if status < 0 {
            return Err(if status == STATUS_OBJECT_NAME_COLLISION {
                DirError::AlreadyExists { name: name.to_owned() }
            } else {
                DirError::Io(nt_to_io(status))
            });
        }
        // SAFETY: NtCreateFile wrote a valid handle.
        let dir_handle = unsafe { OwnedHandle::from_raw_handle(handle) };
        verify_dir(&dir_handle, name, policy)?;
        Ok(VerifiedDir { handle: dir_handle })
    }

    /// Creates a private file for `owner_user` only (and trusted accounts).
    pub fn create_file_private(&self, name: &str, owner_user: &Sid) -> Result<std::fs::File, DirError> {
        if !component_is_valid(name) || name.contains(':') {
            return Err(DirError::Io(io::Error::new(io::ErrorKind::InvalidInput, format!("name `{name}` is not valid"))));
        }
        let sddl = private_file_sddl(owner_user);
        let sec_desc = build_security_descriptor(&sddl)?;
        let wide: Vec<u16> = name.encode_utf16().collect();
        let result = open_or_create_file_handle(
            self.handle.as_raw_handle(),
            &wide,
            // DELETE lets `publish_file` rename through this very handle, so the name is never reopened.
            GENERIC_READ | GENERIC_WRITE | SYNCHRONIZE | DELETE,
            FILE_SHARE_NONE,
            FILE_CREATE,
            0,
            sec_desc,
        );
        // SAFETY: `sec_desc` was allocated by ConvertStringSecurityDescriptorToSecurityDescriptorW.
        unsafe { LocalFree(sec_desc as HLOCAL) };
        let handle = result.map_err(|s| {
            if s == STATUS_OBJECT_NAME_COLLISION { DirError::AlreadyExists { name: name.to_owned() } } else { DirError::Io(nt_to_io(s)) }
        })?;
        Ok(std::fs::File::from(handle))
    }

    /// Creates an anchor file (admin owned, `reader` gets read-only).
    pub fn create_file_admin_readable(&self, name: &str, reader: &Sid) -> Result<std::fs::File, DirError> {
        if !component_is_valid(name) || name.contains(':') {
            return Err(DirError::Io(io::Error::new(io::ErrorKind::InvalidInput, format!("name `{name}` is not valid"))));
        }
        let sddl = admin_readable_sddl(reader);
        let sec_desc = build_security_descriptor(&sddl)?;
        let wide: Vec<u16> = name.encode_utf16().collect();
        let result = open_or_create_file_handle(
            self.handle.as_raw_handle(),
            &wide,
            GENERIC_READ | GENERIC_WRITE | SYNCHRONIZE,
            FILE_SHARE_NONE,
            FILE_CREATE,
            0,
            sec_desc,
        );
        // SAFETY: `sec_desc` was allocated by ConvertStringSecurityDescriptorToSecurityDescriptorW.
        unsafe { LocalFree(sec_desc as HLOCAL) };
        let handle = result.map_err(|s| {
            if s == STATUS_OBJECT_NAME_COLLISION { DirError::AlreadyExists { name: name.to_owned() } } else { DirError::Io(nt_to_io(s)) }
        })?;
        Ok(std::fs::File::from(handle))
    }

    /// Opens an existing file for reading, verifying security and no reparse points.
    ///
    /// Returns `Ok(None)` if the file does not exist.
    pub fn open_file_read(&self, name: &str, expected: &FileExpect) -> Result<Option<std::fs::File>, DirError> {
        if !component_is_valid(name) || name.contains(':') {
            return Err(DirError::Io(io::Error::new(io::ErrorKind::InvalidInput, format!("name `{name}` is not valid"))));
        }
        let wide: Vec<u16> = name.encode_utf16().collect();
        let handle = match open_or_create_file_handle(
            self.handle.as_raw_handle(),
            &wide,
            GENERIC_READ | SYNCHRONIZE | READ_CONTROL,
            FILE_SHARE_READ,
            FILE_OPEN,
            0,
            core::ptr::null(),
        ) {
            Ok(h) => h,
            Err(s) if is_not_found_status(s) => return Ok(None),
            Err(s) => return Err(open_error(s, name)),
        };
        // Check reparse.
        // SAFETY: zeroed is valid for FILE_ATTRIBUTE_TAG_INFO.
        let mut tag_info: FILE_ATTRIBUTE_TAG_INFO = unsafe { core::mem::zeroed() };
        // SAFETY: the handle is live, and the buffer is the zeroed struct that matches the information class, passed with its exact size.
        if unsafe {
            GetFileInformationByHandleEx(
                handle.as_raw_handle(),
                FileAttributeTagInfo,
                &raw mut tag_info as *mut c_void,
                core::mem::size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
            )
        } == 0
        {
            return Err(DirError::Io(io::Error::last_os_error()));
        }
        if tag_info.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(DirError::Reparse { component: name.to_owned() });
        }
        if tag_info.FileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
            return Err(DirError::NotRegularFile { name: name.to_owned() });
        }
        // Check link count == 1.
        // SAFETY: zeroed is valid for FILE_STANDARD_INFO.
        let mut std_info: FILE_STANDARD_INFO = unsafe { core::mem::zeroed() };
        // SAFETY: the handle is live, and the buffer is the zeroed struct that matches the information class, passed with its exact size.
        if unsafe {
            GetFileInformationByHandleEx(
                handle.as_raw_handle(),
                FileStandardInfo,
                &raw mut std_info as *mut c_void,
                core::mem::size_of::<FILE_STANDARD_INFO>() as u32,
            )
        } == 0
        {
            return Err(DirError::Io(io::Error::last_os_error()));
        }
        if std_info.NumberOfLinks != 1 {
            return Err(DirError::NotRegularFile { name: name.to_owned() });
        }
        // Check DACL/owner.
        let descriptor = read_descriptor(handle.as_raw_handle(), name)?;
        if !expected.is_met_by(&descriptor) {
            return Err(DirError::UnsafeAcl { component: name.to_owned() });
        }
        Ok(Some(std::fs::File::from(handle)))
    }

    /// Renames `staged` to `final_name` without replacing an existing target.
    ///
    /// Uses `NtSetInformationFile` with `FileRenameInformation` and `ReplaceIfExists: false`.
    /// If the target already exists, returns `AlreadyExists` and leaves both files unchanged.
    /// After a successful rename, flushes the directory; flush failure returns `Uncertain`.
    pub fn publish_no_replace(&self, staged: &str, final_name: &str) -> Result<(), DirError> {
        if !component_is_valid(staged) || !component_is_valid(final_name) {
            return Err(DirError::Io(io::Error::new(io::ErrorKind::InvalidInput, "staged or final_name is not a valid component")));
        }
        // Open `staged` relative to self with DELETE | SYNCHRONIZE so we can rename it.
        let staged_wide: Vec<u16> = staged.encode_utf16().collect();
        let staged_handle = open_or_create_file_handle(
            self.handle.as_raw_handle(),
            &staged_wide,
            DELETE | SYNCHRONIZE,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            FILE_OPEN,
            0,
            core::ptr::null(),
        )
        .map_err(|s| if is_not_found_status(s) { DirError::NotFound { component: staged.to_owned() } } else { DirError::Io(nt_to_io(s)) })?;

        self.rename_no_replace(staged_handle.as_raw_handle(), final_name)?;

        self.sync()
    }

    /// Publishes `file`, created by [`VerifiedDir::create_file_private`] in this directory, as `final_name` without
    /// replacing an existing target, renaming through the handle that wrote it.
    ///
    /// The staged name is never reopened, so another process cannot swap in a different file between the write and
    /// the rename: the creating handle denies every other open (`FILE_SHARE_NONE`) until it is dropped. The caller
    /// flushes the file first. After the rename the directory is flushed; a flush failure returns `Uncertain`.
    pub fn publish_file(&self, file: std::fs::File, final_name: &str) -> Result<(), DirError> {
        if !component_is_valid(final_name) {
            return Err(DirError::Io(io::Error::new(io::ErrorKind::InvalidInput, "final_name is not a valid component")));
        }
        self.rename_no_replace(file.as_raw_handle(), final_name)?;
        drop(file);
        self.sync()
    }

    /// Renames the file open as `source` into this directory under `final_name`, without replacing a target.
    ///
    /// Uses `NtSetInformationFile` with `FileRenameInformation` and `ReplaceIfExists: false`. If the target already
    /// exists, returns `AlreadyExists` and leaves both files unchanged. `source` must have been opened with DELETE.
    fn rename_no_replace(&self, source: HANDLE, final_name: &str) -> Result<(), DirError> {
        // FILE_RENAME_INFORMATION ends in a flexible array of UTF-16 units: allocate the fixed part plus the name.
        let final_wide: Vec<u16> = final_name.encode_utf16().collect();
        let name_bytes = final_wide.len() * 2;
        // The fixed part up to the name, plus the name; never less than the struct itself.
        let total = (core::mem::offset_of!(FILE_RENAME_INFORMATION, FileName) + name_bytes).max(core::mem::size_of::<FILE_RENAME_INFORMATION>());
        // The struct holds a HANDLE, so the buffer needs pointer alignment: `u64` gives 8 bytes on every target.
        let mut buf: Vec<u64> = vec![0u64; total.div_ceil(8)];
        let base = buf.as_mut_ptr().cast::<u8>();
        // SAFETY: `buf` is zeroed, 8-byte aligned and at least `total` bytes, which covers every fixed field and the
        // name that starts at the offset of `FileName`. Everything is written through pointers derived from the
        // allocation base, never through a reference to the one-unit array that declares the field.
        unsafe {
            let info = base.cast::<FILE_RENAME_INFORMATION>();
            // Flags 0 is ReplaceIfExists false and no other rename option.
            (*info).Anonymous.Flags = 0;
            (*info).RootDirectory = core::ptr::null_mut();
            (*info).FileNameLength = name_bytes as u32;
            let dst = base.add(core::mem::offset_of!(FILE_RENAME_INFORMATION, FileName)).cast::<u16>();
            core::ptr::copy_nonoverlapping(final_wide.as_ptr(), dst, final_wide.len());
        }

        let mut iosb = IO_STATUS_BLOCK::default();
        // SAFETY: `buf` holds a valid FILE_RENAME_INFORMATION of `total` bytes, with the full name, and `source` is
        // a live handle opened with DELETE access.
        let status = unsafe { NtSetInformationFile(source, &mut iosb, buf.as_ptr() as *const c_void, total as u32, FileRenameInformation) };
        if status < 0 {
            return Err(if status == STATUS_OBJECT_NAME_COLLISION {
                DirError::AlreadyExists { name: final_name.to_owned() }
            } else {
                DirError::Io(nt_to_io(status))
            });
        }
        Ok(())
    }

    /// Flushes this directory's entries to stable storage, so a rename into it survives a power loss.
    ///
    /// Any failure is [`DirError::Uncertain`]: what was published may or may not be durable.
    pub fn sync(&self) -> Result<(), DirError> {
        // Flushing a directory needs a handle with FILE_WRITE_DATA, which the read-only handle of `self` lacks. An
        // empty name relative to `self` re-opens that same directory, so no path is walked again.
        let mut iosb3 = IO_STATUS_BLOCK::default();
        let mut dir_write_handle: HANDLE = core::ptr::null_mut();
        let empty_name = UNICODE_STRING { Length: 0, MaximumLength: 0, Buffer: core::ptr::null_mut() };
        let oa_self = OBJECT_ATTRIBUTES {
            Length: core::mem::size_of::<OBJECT_ATTRIBUTES>() as u32,
            RootDirectory: self.handle.as_raw_handle(),
            ObjectName: &empty_name as *const UNICODE_STRING,
            Attributes: OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE,
            SecurityDescriptor: core::ptr::null(),
            SecurityQualityOfService: core::ptr::null(),
        };
        // SAFETY: opening the directory handle itself (empty relative name) for write access; the
        // handle in RootDirectory is the verified VerifiedDir handle.
        let flush_status = unsafe {
            NtCreateFile(
                &mut dir_write_handle,
                FILE_WRITE_DATA | SYNCHRONIZE,
                &oa_self,
                &mut iosb3,
                core::ptr::null(),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                FILE_OPEN,
                FILE_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
                core::ptr::null(),
                0,
            )
        };
        if flush_status < 0 {
            return Err(DirError::Uncertain(nt_to_io(flush_status)));
        }
        // SAFETY: NtCreateFile returned a valid handle.
        let dir_write = unsafe { OwnedHandle::from_raw_handle(dir_write_handle) };
        // SAFETY: FlushFileBuffers on a valid writable directory handle.
        if unsafe { FlushFileBuffers(dir_write.as_raw_handle()) } == 0 {
            return Err(DirError::Uncertain(io::Error::last_os_error()));
        }
        Ok(())
    }

    /// Creates or opens a lock file with exclusive share mode (no readers/writers/deleters).
    ///
    /// A second opener gets `ERROR_SHARING_VIOLATION`, surfaced as `Io(WouldBlock)`.
    pub fn lock(&self, name: &str, owner_user: &Sid) -> Result<DirLock, DirError> {
        if !component_is_valid(name) {
            return Err(DirError::Io(io::Error::new(io::ErrorKind::InvalidInput, format!("name `{name}` is not valid"))));
        }
        let sddl = private_file_sddl(owner_user);
        let sec_desc = build_security_descriptor(&sddl)?;
        let wide: Vec<u16> = name.encode_utf16().collect();
        let result = open_or_create_file_handle(
            self.handle.as_raw_handle(),
            &wide,
            GENERIC_READ | GENERIC_WRITE | SYNCHRONIZE,
            FILE_SHARE_NONE,
            FILE_OPEN_IF,
            0,
            sec_desc,
        );
        // SAFETY: `sec_desc` was allocated by ConvertStringSecurityDescriptorToSecurityDescriptorW.
        unsafe { LocalFree(sec_desc as HLOCAL) };
        let handle = result.map_err(|s| {
            if s == STATUS_SHARING_VIOLATION { DirError::Io(io::Error::from(io::ErrorKind::WouldBlock)) } else { DirError::Io(nt_to_io(s)) }
        })?;
        Ok(DirLock { _handle: handle })
    }

    /// Constructs a `VerifiedDir` from an arbitrary handle, only available in tests.
    #[cfg(test)]
    pub(crate) fn for_test(handle: OwnedHandle) -> VerifiedDir {
        VerifiedDir { handle }
    }
}

// ── SDDL descriptor builder ───────────────────────────────────────────────────────────────────────

/// Converts an SDDL string to a security descriptor allocated by `LocalAlloc`.
///
/// The caller must free the returned pointer with `LocalFree`.
fn build_security_descriptor(sddl: &str) -> Result<*const SECURITY_DESCRIPTOR, DirError> {
    let wide = to_wide(sddl);
    let mut raw: PSECURITY_DESCRIPTOR = core::ptr::null_mut();
    let mut size = 0u32;
    // SAFETY: `wide` is a null-terminated wide string; on success the API allocates a descriptor
    // with LocalAlloc and writes its address to `raw`; the caller must free it with LocalFree.
    let ok = unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(wide.as_ptr(), SDDL_REVISION_1, &mut raw, &mut size) };
    if ok == 0 || raw.is_null() {
        return Err(DirError::Io(io::Error::last_os_error()));
    }
    Ok(raw as *const SECURITY_DESCRIPTOR)
}

/// `size` random bytes from the system's preferred generator, for keys, nonces and other secrets.
pub fn random_bytes<const SIZE: usize>() -> io::Result<[u8; SIZE]> {
    let mut bytes = [0u8; SIZE];
    // SAFETY: a null algorithm handle selects the system-preferred generator, and `bytes` is a live buffer of
    // `SIZE` bytes that the call fills completely or leaves alone; no other pointer is involved.
    let status = unsafe {
        BCryptGenRandom(std::ptr::null_mut(), bytes.as_mut_ptr(), u32::try_from(SIZE).unwrap_or(u32::MAX), BCRYPT_USE_SYSTEM_PREFERRED_RNG)
    };
    if status < 0 {
        return Err(io::Error::other(format!("the system random generator failed with {status:#010x}")));
    }
    Ok(bytes)
}

/// `text` as a null-terminated wide string.
fn to_wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The number of `u16`s of the null-terminated string `text` before its terminator.
fn wide_len(text: *const u16) -> usize {
    let mut length = 0;
    // SAFETY: the caller guarantees a null-terminated string, so reading stops at its terminator.
    while unsafe { *text.add(length) } != 0 {
        length += 1;
    }
    length
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A SID that belongs to no one in particular; only its text matters to the checks.
    const USER: &str = "S-1-5-21-1004336348-1177238915-682003330-1001";
    /// A second such SID.
    const OTHER: &str = "S-1-5-21-1004336348-1177238915-682003330-1002";

    #[test]
    fn the_accounts_that_own_a_default_windows_drive_root_are_trusted() {
        for sid in ["S-1-5-18", "S-1-5-32-544", "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464"] {
            assert!(is_trusted(&Sid::parse(sid).expect("a valid SID")), "{sid}");
        }
        assert!(!is_trusted(&Sid::parse("S-1-5-32-545").expect("a valid SID")));
    }

    fn user() -> Sid {
        Sid::parse(USER).expect("a valid SID")
    }

    fn other() -> Sid {
        Sid::parse(OTHER).expect("a valid SID")
    }

    fn descriptor(sddl: &str) -> Descriptor {
        Descriptor::from_sddl(sddl).expect("valid SDDL")
    }

    /// The SDDL text of an ancestor directory holding `ace` for BUILTIN\Users.
    fn ancestor_with_ace(ace: &str) -> String {
        format!("O:BAG:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA){ace}")
    }

    #[test]
    fn a_parsed_sid_prints_back_its_text() {
        assert_eq!(user().to_string(), USER);
        assert!(Sid::parse("S-1-5-21-not-a-sid").is_err());
    }

    #[test]
    fn ancestor_accepts_a_program_data_like_acl() {
        // The ACL of a ProgramData folder: users may create directories and read, and nothing would let them
        // delete or re-permission what is there.
        let acl = descriptor(&ancestor_with_ace("(A;OICI;0x1200a9;;;BU)"));
        assert!(Policy::Ancestor.is_met_by(&acl));
    }

    #[test]
    fn ancestor_rejects_an_owner_that_is_not_an_administrator() {
        let sddl = format!("O:{USER}D:P(A;OICI;FA;;;SY)");
        assert!(!Policy::Ancestor.is_met_by(&descriptor(&sddl)));
    }

    #[test]
    fn ancestor_rejects_rights_that_let_a_user_take_over_the_directory() {
        // DELETE, WRITE_DAC, FILE_DELETE_CHILD, GENERIC_ALL, and the two neighbours they would be smuggled in with.
        for right in ["0x10000", "0x40000", "0x40", "0x10000000", "0x40000000", "0x80000"] {
            let acl = descriptor(&ancestor_with_ace(&format!("(A;OICI;{right};;;BU)")));
            assert!(!Policy::Ancestor.is_met_by(&acl), "an ACE with {right} was accepted");
        }
    }

    #[test]
    fn ancestor_ignores_an_inherit_only_ace() {
        let acl = descriptor(&ancestor_with_ace("(A;OICIIO;0x10000000;;;BU)"));
        assert!(Policy::Ancestor.is_met_by(&acl));
    }

    #[test]
    fn a_missing_dacl_is_rejected() {
        // No DACL at all gives every account full access.
        let acl = descriptor("O:BA");
        assert!(!Policy::Ancestor.is_met_by(&acl));
        assert!(!Policy::Leaf { user: user() }.is_met_by(&acl));
        assert!(!FileExpect::PrivateTo(user()).is_met_by(&acl));
    }

    #[test]
    fn leaf_accepts_the_descriptor_its_provisioner_writes() {
        let user = user();
        let acl = descriptor(&leaf_sddl(&user));
        assert!(Policy::Leaf { user }.is_met_by(&acl));
    }

    #[test]
    fn leaf_rejects_an_unprotected_acl() {
        let user = user();
        let sddl = format!("O:BAD:(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;;0x1201bf;;;{user})");
        assert!(!Policy::Leaf { user }.is_met_by(&descriptor(&sddl)));
    }

    #[test]
    fn leaf_rejects_an_owner_that_is_not_an_administrator() {
        let user = user();
        let sddl = format!("O:{user}D:P(A;;0x1201bf;;;{user})");
        assert!(!Policy::Leaf { user }.is_met_by(&descriptor(&sddl)));
    }

    #[test]
    fn leaf_rejects_another_principal() {
        let user = user();
        let sddl = format!("O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;;0x1201bf;;;{user})(A;;FR;;;{})", other());
        assert!(!Policy::Leaf { user }.is_met_by(&descriptor(&sddl)));
    }

    #[test]
    fn leaf_rejects_a_user_that_can_change_the_acl() {
        let user = user();
        // 0x1201bf (read and write inside the directory) with WRITE_DAC added.
        let sddl = format!("O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;;0x1601bf;;;{user})");
        assert!(!Policy::Leaf { user }.is_met_by(&descriptor(&sddl)));
    }

    #[test]
    fn leaf_accepts_a_denied_right_for_its_user() {
        // A deny takes nothing away; the user's own allowed ACE carries the directory's rights.
        let user = user();
        let sddl = format!("O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;;0x1201bf;;;{user})(D;;0x40000;;;{user})");
        assert!(Policy::Leaf { user }.is_met_by(&descriptor(&sddl)));
    }

    #[test]
    fn an_ace_type_the_checks_do_not_understand_is_rejected() {
        // An object ACE carries a GUID and grants rights these checks cannot read.
        let sddl = "O:BAD:P(A;OICI;FA;;;SY)(OA;;0x1;00000000-0000-0000-0000-000000000000;;BU)";
        assert!(!Policy::Ancestor.is_met_by(&descriptor(sddl)));
    }

    #[test]
    fn private_file_accepts_the_descriptor_its_provisioner_writes() {
        let user = user();
        let acl = descriptor(&private_file_sddl(&user));
        assert!(FileExpect::PrivateTo(user).is_met_by(&acl));
    }

    #[test]
    fn private_file_rejects_another_account_it_can_read() {
        let user = user();
        let sddl = format!("O:{user}D:P(A;;FA;;;{user})(A;;FA;;;SY)(A;;FA;;;BA)(A;;FR;;;{})", other());
        assert!(!FileExpect::PrivateTo(user).is_met_by(&descriptor(&sddl)));
    }

    #[test]
    fn private_file_rejects_an_unprotected_acl() {
        let user = user();
        let sddl = format!("O:{user}D:(A;;FA;;;{user})(A;;FA;;;SY)");
        assert!(!FileExpect::PrivateTo(user).is_met_by(&descriptor(&sddl)));
    }

    #[test]
    fn admin_readable_accepts_the_anchor_descriptor() {
        let reader = user();
        let acl = descriptor(&admin_readable_sddl(&reader));
        assert!(FileExpect::AdminOwnedReadableBy(reader).is_met_by(&acl));
    }

    #[test]
    fn admin_readable_rejects_a_reader_that_could_change_or_delete_it() {
        let reader = user();
        // FILE_GENERIC_READ (0x120089) with WRITE_DAC added.
        let sddl = format!("O:BAD:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;0x160089;;;{reader})");
        assert!(!FileExpect::AdminOwnedReadableBy(reader).is_met_by(&descriptor(&sddl)));
    }

    #[test]
    fn admin_readable_rejects_a_reader_that_could_write_the_file() {
        // FILE_GENERIC_READ (0x120089) plus one specific write right each: data, append, extended attributes, attributes.
        for write_right in [0x2u32, 0x4, 0x10, 0x100] {
            let reader = user();
            let sddl = format!("O:BAD:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;0x{:x};;;{reader})", 0x0012_0089 | write_right);
            assert!(!FileExpect::AdminOwnedReadableBy(reader).is_met_by(&descriptor(&sddl)), "right {write_right:#x} was accepted");
        }
    }

    #[test]
    fn a_name_too_long_for_a_native_string_is_not_a_component() {
        assert!(component_is_valid(&"a".repeat(255)));
        assert!(!component_is_valid(&"a".repeat(256)));
        // 32,768 units would wrap the 16-bit byte length to zero and open the parent itself.
        assert!(!component_is_valid(&"a".repeat(32_768)));
    }

    #[test]
    fn admin_readable_rejects_an_owner_that_is_not_an_administrator() {
        let reader = user();
        let sddl = format!("O:{reader}D:P(A;;FA;;;SY)(A;;FR;;;{reader})");
        assert!(!FileExpect::AdminOwnedReadableBy(reader).is_met_by(&descriptor(&sddl)));
    }

    #[test]
    fn ancestor_accepts_the_descriptor_its_provisioner_writes() {
        let user = user();
        let acl = descriptor(&ancestor_sddl(&user));
        assert!(Policy::Ancestor.is_met_by(&acl));
    }

    #[test]
    fn a_path_component_must_name_one_child() {
        assert!(component_is_valid("CredentialStore"));
        for bad in ["", ".", "..", "a\\b", "a/b", "a:b", "a\0b"] {
            assert!(!component_is_valid(bad), "{bad:?} was accepted as a component");
        }
    }

    #[test]
    fn random_bytes_are_random_and_the_requested_length() {
        let first = random_bytes::<32>().expect("the system random generator works");
        let second = random_bytes::<32>().expect("the system random generator works");
        assert_eq!(first.len(), 32);
        assert_ne!(first, second);
    }

    /// A fresh directory under the temp folder, opened as a `VerifiedDir` without the trusted chain.
    fn temp_dir() -> (std::path::PathBuf, VerifiedDir) {
        use std::os::windows::fs::OpenOptionsExt;
        let name: [u8; 8] = random_bytes().expect("random bytes");
        let path = std::env::temp_dir().join(format!("linchpin-windows-store-{}", name.iter().map(|b| format!("{b:02x}")).collect::<String>()));
        std::fs::create_dir(&path).expect("create the temp directory");
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS)
            .open(&path)
            .expect("open the directory");
        (path, VerifiedDir::for_test(OwnedHandle::from(file)))
    }

    #[test]
    fn create_file_private_is_exclusive_and_keeps_the_first_bytes() {
        use std::io::Write;
        let (path, dir) = temp_dir();
        let me = Sid::current_user().expect("the current user");
        let mut first = dir.create_file_private("secret", &me).expect("first create");
        first.write_all(b"first").expect("write");
        drop(first);
        assert!(matches!(dir.create_file_private("secret", &me), Err(DirError::AlreadyExists { .. })));
        assert_eq!(std::fs::read(path.join("secret")).expect("read"), b"first");
        drop(dir);
        std::fs::remove_dir_all(path).expect("clean up");
    }

    #[test]
    fn publish_no_replace_leaves_an_existing_target_alone() {
        use std::io::Write;
        let (path, dir) = temp_dir();
        let me = Sid::current_user().expect("the current user");
        for (name, bytes) in [("staged", b"new"), ("target", b"old")] {
            let mut file = dir.create_file_private(name, &me).expect("create");
            file.write_all(bytes).expect("write");
        }
        assert!(matches!(dir.publish_no_replace("staged", "target"), Err(DirError::AlreadyExists { .. })));
        assert_eq!(std::fs::read(path.join("target")).expect("read"), b"old");
        assert_eq!(std::fs::read(path.join("staged")).expect("read"), b"new");
        dir.publish_no_replace("staged", "free").expect("an unused name is published");
        assert_eq!(std::fs::read(path.join("free")).expect("read"), b"new");
        assert!(!path.join("staged").exists());
        drop(dir);
        std::fs::remove_dir_all(path).expect("clean up");
    }
}
