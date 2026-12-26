use crate::i18n::tr;
use std::fmt;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub enum Error {
    /// The archive or a member needs a password; `true` when one was given and
    /// it is wrong.
    Password(bool),
    Cancelled,
    /// Not an archive, or one of a kind that is not supported.
    Unknown(String),
    /// The data does not match its checksum, or cannot be decoded.
    Corrupt(String),
    MissingVolume(String),
    Locked,
    Msg(String),
    Io(std::io::Error),
}

impl Error {
    pub fn msg(text: impl Into<String>) -> Self {
        Error::Msg(text.into())
    }
    pub fn corrupt(text: impl Into<String>) -> Self {
        Error::Corrupt(text.into())
    }
    pub fn is_password(&self) -> bool {
        matches!(self, Error::Password(_))
    }
    /// The exit code WinRAR's command line uses for this kind of error.
    pub fn exit_code(&self) -> i32 {
        match self {
            Error::Password(_) => 11,
            Error::Cancelled => 255,
            Error::Unknown(_) => 13,
            Error::Corrupt(_) => 3,
            Error::MissingVolume(_) => 6,
            Error::Locked => 4,
            Error::Msg(_) => 2,
            Error::Io(e) if e.kind() == std::io::ErrorKind::OutOfMemory => 8,
            Error::Io(e) if e.kind() == std::io::ErrorKind::NotFound => 6,
            Error::Io(_) => 5,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Password(true) => f.write_str(tr("Kata sandi salah", "Wrong password")),
            Error::Password(false) => f.write_str(tr(
                "Arsip ini memerlukan kata sandi",
                "A password is required",
            )),
            Error::Cancelled => f.write_str(tr("Dibatalkan", "Cancelled")),
            Error::Unknown(name) => write!(
                f,
                "{name}: {}",
                tr(
                    "format tidak dikenal atau arsip rusak",
                    "the archive is either in an unknown format or damaged"
                )
            ),
            Error::Corrupt(what) => {
                write!(f, "{}: {what}", tr("Data rusak", "The data is damaged"))
            }
            Error::MissingVolume(name) => {
                write!(
                    f,
                    "{}: {name}",
                    tr("Volume tidak ditemukan", "Volume not found")
                )
            }
            Error::Locked => f.write_str(tr(
                "Arsip dikunci dan tidak bisa diubah",
                "The archive is locked and cannot be changed",
            )),
            Error::Msg(text) => f.write_str(text),
            Error::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for Error {}

/// Carries [`Error::Cancelled`] and [`Error::Password`] through `io::Error`,
/// which is all the format libraries pass on.
#[derive(Debug)]
struct Wrapped(Error);
impl fmt::Display for Wrapped {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}
impl std::error::Error for Wrapped {}

impl From<Error> for std::io::Error {
    fn from(e: Error) -> Self {
        match e {
            Error::Io(e) => e,
            other => std::io::Error::other(Wrapped(other)),
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        if e.get_ref().is_some_and(|inner| inner.is::<Wrapped>()) {
            let inner = e.into_inner().expect("checked above");
            return inner.downcast::<Wrapped>().expect("checked above").0;
        }
        use std::io::ErrorKind::{InvalidData, UnexpectedEof};
        if matches!(e.kind(), InvalidData | UnexpectedEof) {
            return Error::Corrupt(e.to_string());
        }
        Error::Io(e)
    }
}

impl From<zip::result::ZipError> for Error {
    fn from(e: zip::result::ZipError) -> Self {
        use zip::result::ZipError as Z;
        match e {
            Z::Io(e) => e.into(),
            Z::InvalidPassword => Error::Password(true),
            Z::UnsupportedArchive(m) if m == zip::result::ZipError::PASSWORD_REQUIRED => {
                Error::Password(false)
            }
            other => Error::Corrupt(other.to_string()),
        }
    }
}

impl From<sevenz_rust2::Error> for Error {
    fn from(e: sevenz_rust2::Error) -> Self {
        use sevenz_rust2::Error as S;
        match e {
            S::PasswordRequired => Error::Password(false),
            S::MaybeBadPassword(e) => match Error::from(e) {
                Error::Cancelled => Error::Cancelled,
                _ => Error::Password(true),
            },
            S::Io(e, _) => e.into(),
            S::FileOpen(e, _) => e.into(),
            other => Error::Corrupt(other.to_string()),
        }
    }
}

impl From<rars::Error> for Error {
    fn from(e: rars::Error) -> Self {
        use rars::ErrorKind as K;
        match e.kind() {
            K::PasswordRequired => Error::Password(false),
            K::BadPassword => Error::Password(true),
            K::Cancelled => Error::Cancelled,
            K::Io => Error::Msg(e.to_string()),
            K::InvalidArchive | K::ChecksumMismatch => Error::Corrupt(e.to_string()),
            _ => Error::Msg(e.to_string()),
        }
    }
}

impl From<unarc_rs::error::ArchiveError> for Error {
    fn from(e: unarc_rs::error::ArchiveError) -> Self {
        use unarc_rs::error::ArchiveError as A;
        match e {
            A::Io(e) => e.into(),
            A::PasswordRequired { .. } | A::EncryptionRequired { .. } => Error::Password(false),
            A::InvalidPassword { .. } => Error::Password(true),
            A::UnsupportedFormat(m) => Error::Unknown(m),
            other => Error::Corrupt(other.to_string()),
        }
    }
}
