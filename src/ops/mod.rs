//! Machine-level operations: the bin shim, terminal restore after an
//! abnormal exit, and uninstall.

pub mod bin_shadow;
pub mod terminal_restore;
pub mod uninstall;

#[cfg(test)]
mod uninstall_tests;

#[cfg(test)]
mod uninstall_extra_tests;
