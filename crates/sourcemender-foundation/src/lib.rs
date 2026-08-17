//! Small validated primitives shared by SourceMender's deterministic core.

mod error;
mod fingerprint;
mod path;
mod timestamp;

pub use error::FoundationError;
pub use fingerprint::Fingerprint;
pub use path::{contains_private_path, secret_prefix_is_inside_url, ProjectRelativePath};
pub use timestamp::UtcTimestamp;
