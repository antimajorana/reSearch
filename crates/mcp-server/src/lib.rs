//! Library surface of `mcp-server` exposing approval transport and Solve MCP router wiring
//! for `core` binary startup and integration tests (`solve-s15-cli-parity`).

pub mod approver;
pub mod guided_gate;
pub mod schema;
pub mod solve_verifier_wire;
pub mod solve_wire;
