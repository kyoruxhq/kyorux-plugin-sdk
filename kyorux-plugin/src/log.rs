//! Gateway diagnostics. Never log credentials, bodies or secrets.
//! The host escapes controls and allows up to 16 visible messages of 1 KiB
//! per phase, with room for one more error. All body chunks share this budget.
use crate::bindings::kyorux::plugin::runtime::Level;

fn write(level: Level, message: &str) {
    #[cfg(target_arch = "wasm32")]
    crate::bindings::kyorux::plugin::runtime::write(level, message);
    #[cfg(not(target_arch = "wasm32"))]
    eprintln!("{level:?} {}", message.escape_debug());
}
pub fn debug(message: &str) {
    write(Level::Debug, message)
}
pub fn info(message: &str) {
    write(Level::Info, message)
}
pub fn warn(message: &str) {
    write(Level::Warn, message)
}
pub fn error(message: &str) {
    write(Level::Error, message)
}
