//! Forge core. The command line, coding agents (MCP), the window and paired devices all call this library. Docker
//! supervises everything that runs, and one small keeper process per running project ends links and renews AWS
//! credentials.

pub mod api;
pub mod approve;
pub mod ask;
pub mod aws;
pub mod bypass;
pub mod clean;
pub mod code;
pub mod detect;
pub mod docker;
pub mod dotenv;
pub mod envfile;
pub mod helper;
pub mod import;
pub mod keep;
pub mod link;
pub mod mcp;
pub mod model;
pub mod moving;
pub mod net;
pub mod power;
pub mod run;
pub mod services;
pub mod share;
pub mod vault;

pub type Done = anyhow::Result<()>;
