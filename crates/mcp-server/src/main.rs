//! Local stdio MCP host for the pure Fare Solver APIs.

#![forbid(unsafe_code)]

use std::io::{self, BufRead, Write};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let stdin = io::stdin();
    let mut stdout = io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let request = match serde_json::from_str(&line) {
            Ok(request) => request,
            Err(error) => {
                serde_json::to_writer(
                    &mut stdout,
                    &fare_solver_mcp_server::parse_error(&error.to_string()),
                )?;
                writeln!(stdout)?;
                stdout.flush()?;
                continue;
            }
        };
        if let Some(response) = fare_solver_mcp_server::handle(&request) {
            serde_json::to_writer(&mut stdout, &response)?;
            writeln!(stdout)?;
            stdout.flush()?;
        }
    }
    Ok(())
}
