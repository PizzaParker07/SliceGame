//! Minecraft'ta yetkililer ve yasaklar.

use std::path::Path;

use slice_proto::Role;

use crate::allow::property;

/// `op` komutunun verdiği yetki: `op-permission-level`, yazmıyorsa 4. Yalnızca 3 ve 4
/// bizim karşılığı olan yetkilerdir.
pub fn op_role(folder: &Path) -> Option<Role> {
    let level = property(folder, "op-permission-level");
    role(level.and_then(|level| level.parse().ok()).unwrap_or(4))
}

pub fn role(level: u8) -> Option<Role> {
    match level {
        4 => Some(Role::Owner),
        3 => Some(Role::Moderator),
        _ => None,
    }
}
