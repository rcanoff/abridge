//! Fixed Notes JXA. User input is passed only as JSON on stdin.

/// Error text the script raises when a delete targets a note already in Recently Deleted, where
/// Notes' delete would erase it for good. Sent in the request so script and mapper share it.
pub(crate) const NOTE_IN_RECENTLY_DELETED: &str = "ABRIDGE_NOTE_IN_RECENTLY_DELETED";

/// The live note is newer, its attachment count differs, or it left the authorized folder since
/// the snapshot just read. Also raised when an authorized destination no longer matches.
pub(crate) const NOTE_CHANGED: &str = "ABRIDGE_NOTE_CHANGED";

/// The live folder gained a note or subfolder after the snapshot said it was empty.
pub(crate) const FOLDER_NOT_EMPTY: &str = "ABRIDGE_FOLDER_NOT_EMPTY";

pub(crate) const JXA_SCRIPT: &str = include_str!("write.js");
