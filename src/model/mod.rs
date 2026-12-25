//! Model selection and routing: configuration, the model catalog, the
//! router that picks one, and the title generator that runs on it.

pub mod auth_watch;
pub mod bootstrap;
pub mod config;
pub mod config_cmd;
pub mod config_write;
pub mod doctor_cmd;
pub mod fallback;
pub mod identity;
pub mod lite_pin;
pub mod persist;
pub mod picker_rows;
pub mod presets;
pub mod router;
mod scan;
pub mod store;
pub mod switch;
pub mod theme_config;
pub mod title;
