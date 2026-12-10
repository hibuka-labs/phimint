//! Machine-level operations: the bin shim, terminal restore after an
//! abnormal exit, uninstall, and the `phimint <subcommand>` runners.

pub mod bin_shadow;
pub mod subcommands;
pub mod terminal_restore;
pub mod uninstall;

#[cfg(test)]
mod uninstall_tests;

#[cfg(test)]
mod uninstall_extra_tests;
