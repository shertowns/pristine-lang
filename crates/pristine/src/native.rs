//! Client catalog externs (temporary until unified into Engine in Step 3).
pub(super) mod client;
use super::*;

pub(super) fn body(f: &Function, types: &[Applied]) -> String {
    assert!(f.native_client);
    client::body(f, types)
}
