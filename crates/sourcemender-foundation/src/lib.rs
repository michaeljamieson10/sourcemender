//! Small validated primitives shared by `SourceMender`'s deterministic core.

#![cfg_attr(
    not(test),
    deny(
        clippy::expect_used,
        clippy::needless_pass_by_value,
        clippy::panic,
        clippy::redundant_closure_for_method_calls,
        clippy::todo,
        clippy::unimplemented,
        clippy::unwrap_used
    )
)]
#![deny(missing_docs)]
#![deny(clippy::doc_markdown)]
#![deny(clippy::missing_errors_doc)]
#![deny(unreachable_pub)]

mod error;
mod fingerprint;
mod path;
mod timestamp;

pub use error::FoundationError;
pub use fingerprint::{Fingerprint, FingerprintWriter};
pub use path::{contains_private_path, secret_prefix_is_inside_url, ProjectRelativePath};
pub use timestamp::UtcTimestamp;
